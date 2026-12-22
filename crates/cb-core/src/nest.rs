//! Packs parts on the bed to save material.
//!
//! Parts are drawn on a grid of small cells, spacing included, and each takes
//! the lowest free place, the largest ones first. Real outlines are used, so
//! small parts can go in the hollows and holes of others.

use crate::geom::{Join, Region, RegionOp};
use crate::project::Project;
use crate::shape::{Shape, ShapeId, ShapeKind};
use crate::{Command, CommandError};
use kurbo::{Affine, Point, Rect, Vec2};
use std::collections::HashSet;

/// Cells along the longer side of the bed.
const CELLS: f64 = 500.0;
/// Beds added at the right when the first one is full.
const MAX_SHEETS: u32 = 50;
const SHEET_GAP_MM: f64 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NestOptions {
    /// Between two parts.
    pub spacing_mm: f64,
    /// Kept free along the sides of the bed.
    pub margin_mm: f64,
    /// Lets parts turn by quarters.
    pub rotate: bool,
}

impl Default for NestOptions {
    fn default() -> Self {
        Self {
            spacing_mm: 2.0,
            margin_mm: 5.0,
            rotate: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Nesting {
    /// Moves every part as one undo step.
    pub command: Command,
    /// Parts, a part being shapes that touch or lie on each other.
    pub parts: usize,
    /// Parts placed at the right of the bed because it was full.
    pub outside: usize,
}

/// A part, turned, drawn as runs of cells.
struct Mask {
    width: usize,
    rows: Vec<Vec<u64>>,
    /// From the part to the corner of the mask.
    affine: Affine,
}

struct Part {
    ids: Vec<ShapeId>,
    region: Region,
    bounds: Rect,
}

struct Sheet {
    width: usize,
    rows: Vec<Vec<u64>>,
}

impl Sheet {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            rows: vec![vec![0; width.div_ceil(64)]; height],
        }
    }

    fn fits(&self, mask: &Mask, x: usize, y: usize) -> bool {
        let (word, bit) = (x / 64, x % 64);
        mask.rows.iter().zip(&self.rows[y..]).all(|(part, row)| {
            part.iter().enumerate().all(|(i, bits)| {
                let low = row.get(word + i).copied().unwrap_or(0);
                let high = row.get(word + i + 1).copied().unwrap_or(0);
                let under = if bit == 0 {
                    low
                } else {
                    low >> bit | high << (64 - bit)
                };
                under & bits == 0
            })
        })
    }

    fn add(&mut self, mask: &Mask, x: usize, y: usize) {
        let (word, bit) = (x / 64, x % 64);
        for (part, row) in mask.rows.iter().zip(&mut self.rows[y..]) {
            for (i, bits) in part.iter().enumerate() {
                if let Some(slot) = row.get_mut(word + i) {
                    *slot |= bits << bit;
                }
                if bit > 0
                    && let Some(slot) = row.get_mut(word + i + 1)
                {
                    *slot |= bits >> (64 - bit);
                }
            }
        }
    }

    /// Lowest free place, then the leftmost.
    fn find(&self, mask: &Mask) -> Option<(usize, usize)> {
        let last_x = self.width.checked_sub(mask.width)?;
        let last_y = self.rows.len().checked_sub(mask.rows.len())?;
        (0..=last_y)
            .flat_map(|y| (0..=last_x).map(move |x| (x, y)))
            .find(|(x, y)| self.fits(mask, *x, *y))
    }
}

fn box_region(r: Rect) -> Region {
    use crate::geom::{FillRule, Polyline};
    let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
    let line = Polyline::closed(corners.map(Point::from).to_vec());
    Region::from_polylines(&[line], FillRule::NonZero)
}

/// Area a shape takes. Pictures and open lines take their whole box.
fn footprint(shape: &Shape) -> Region {
    let bounds = shape.bounding_box();
    // A straight line has a box without area.
    let bounds = Rect::new(
        bounds.x0 - 0.01,
        bounds.y0 - 0.01,
        bounds.x1 + 0.01,
        bounds.y1 + 0.01,
    );
    let closed = shape.leaves().iter().all(|leaf| {
        !matches!(leaf.shape.kind, ShapeKind::Image(_))
            && crate::geom::flatten(&leaf.path(), 0.1)
                .iter()
                .all(|l| l.closed)
    });
    let region = if closed {
        shape.region()
    } else {
        Region::default()
    };
    if region.is_empty() {
        box_region(bounds)
    } else {
        region
    }
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// Joins the shapes that share some area: a plate, its holes and its text are
/// one part.
fn parts_of(shapes: &[&Shape]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for shape in shapes {
        let mut own = Part {
            ids: vec![shape.id],
            region: footprint(shape),
            bounds: shape.bounding_box(),
        };
        let mut apart = Vec::with_capacity(parts.len() + 1);
        for part in parts {
            let shared = overlap(part.bounds, own.bounds)
                && part
                    .region
                    .combine(&own.region, RegionOp::Intersection)
                    .area()
                    > 0.01;
            if shared {
                own.ids.extend(part.ids);
                own.region = own.region.combine(&part.region, RegionOp::Union);
                own.bounds = own.bounds.union(part.bounds);
            } else {
                apart.push(part);
            }
        }
        apart.push(own);
        parts = apart;
    }
    parts
}

/// Cells whose center is in the region, for a grid that starts at `corner`.
fn draw(region: &Region, corner: Point, cell: f64, width: usize, height: usize) -> Vec<Vec<u64>> {
    let mut crossings: Vec<Vec<f64>> = vec![Vec::new(); height];
    for contour in region.contours() {
        for (a, b) in contour.segments() {
            let (low, high) = if a.y < b.y { (a, b) } else { (b, a) };
            let row = |y: f64| ((y - corner.y) / cell - 0.5).ceil().max(0.0) as usize;
            for (r, line) in crossings
                .iter_mut()
                .enumerate()
                .take(row(high.y).min(height))
                .skip(row(low.y))
            {
                let y = corner.y + (r as f64 + 0.5) * cell;
                line.push(low.x + (y - low.y) / (high.y - low.y) * (high.x - low.x));
            }
        }
    }
    crossings
        .into_iter()
        .map(|mut line| {
            let mut bits = vec![0_u64; width.div_ceil(64)];
            line.sort_by(f64::total_cmp);
            for pair in line.as_chunks::<2>().0 {
                let column = |x: f64| ((x - corner.x) / cell - 0.5).ceil().max(0.0) as usize;
                for x in column(pair[0])..column(pair[1]).min(width) {
                    bits[x / 64] |= 1 << (x % 64);
                }
            }
            bits
        })
        .collect()
}

fn mask(part: &Part, quarter: u32, grow: f64, cell: f64) -> Mask {
    let turn = Affine::rotate(std::f64::consts::FRAC_PI_2 * f64::from(quarter));
    let bounds = turn.transform_rect_bbox(part.bounds).inflate(grow, grow);
    let corner = bounds.origin();
    let lines: Vec<_> = part
        .region
        .offset(grow, Join::Round)
        .contours()
        .map(|mut line| {
            for p in &mut line.points {
                *p = turn * *p;
            }
            line
        })
        .collect();
    let region = Region::from_polylines(&lines, crate::geom::FillRule::NonZero);
    let count = |length: f64| (length / cell).ceil().max(1.0) as usize;
    let (width, height) = (count(bounds.width()), count(bounds.height()));
    Mask {
        width,
        rows: draw(&region, corner, cell, width, height),
        affine: Affine::translate(-corner.to_vec2()) * turn,
    }
}

/// Plans the move of `ids`, or of every shape when empty. Shapes that are not
/// moved keep their place and stay clear of the others.
pub fn nest(
    project: &Project,
    ids: &[ShapeId],
    options: &NestOptions,
) -> Result<Nesting, CommandError> {
    let bed = project.bed.rect();
    let spacing = options.spacing_mm;
    if !(0.0..=100.0).contains(&spacing) {
        return Err(CommandError::BadValue("spacing"));
    }
    let area = bed.inset(-options.margin_mm);
    if !(options.margin_mm >= 0.0 && area.width() > 1.0 && area.height() > 1.0) {
        return Err(CommandError::BadValue("margin"));
    }
    let wanted: HashSet<ShapeId> = ids.iter().copied().collect();
    if let Some(missing) = ids.iter().find(|id| project.shape(**id).is_none()) {
        return Err(CommandError::UnknownShape(*missing));
    }
    let burned = |s: &Shape| project.layer(s.layer).is_none_or(|l| !l.is_guide_layer());
    let (moving, fixed): (Vec<&Shape>, Vec<&Shape>) = project
        .shapes()
        .iter()
        .map(AsRef::as_ref)
        .filter(|s| wanted.contains(&s.id) || burned(s))
        .partition(|s| wanted.is_empty() || wanted.contains(&s.id));
    if moving.is_empty() {
        return Err(CommandError::NothingSelected);
    }
    let mut parts = parts_of(&moving);
    parts.sort_by(|a, b| b.region.area().total_cmp(&a.region.area()));

    let cell = (area.width().max(area.height()) / CELLS).max(0.2);
    // A cell counts as soon as the part comes near its center, so that no
    // corner hides between two centers.
    let grow = spacing / 2.0 + cell * std::f64::consts::FRAC_1_SQRT_2;
    let grid = area.inflate(grow, grow);
    let size = |length: f64| (length / cell).floor() as usize;
    let new_sheet = || Sheet::new(size(grid.width()), size(grid.height()));
    let mut first = new_sheet();
    for shape in fixed {
        let region = footprint(shape).offset(grow, Join::Round);
        let rows = draw(&region, grid.origin(), cell, first.width, first.rows.len());
        for (row, bits) in first.rows.iter_mut().zip(rows) {
            row.iter_mut().zip(bits).for_each(|(a, b)| *a |= b);
        }
    }
    let mut sheets = vec![first];
    let mut commands = Vec::with_capacity(parts.len());
    let mut outside = 0;
    // Where parts larger than the bed go, one after the other.
    let mut beside = bed.x0 + (bed.width() + SHEET_GAP_MM) * f64::from(MAX_SHEETS);
    let quarters = if options.rotate { 4 } else { 1 };
    for part in &parts {
        let masks: Vec<Mask> = (0..quarters)
            .map(|q| mask(part, q, grow, cell))
            .filter(|m| m.width <= sheets[0].width && m.rows.len() <= sheets[0].rows.len())
            .collect();
        let mut place = None;
        let mut index = 0;
        while place.is_none() && !masks.is_empty() && index < MAX_SHEETS as usize {
            if index == sheets.len() {
                sheets.push(new_sheet());
            }
            place = masks
                .iter()
                .filter_map(|m| Some((m, sheets[index].find(m)?)))
                .min_by_key(|(m, (x, y))| (y + m.rows.len(), x + m.width));
            if let Some((m, (x, y))) = place {
                sheets[index].add(m, x, y);
            } else {
                index += 1;
            }
        }
        let affine = match place {
            Some((m, (x, y))) => {
                let shift = Vec2::new(
                    grid.x0 + x as f64 * cell + index as f64 * (bed.width() + SHEET_GAP_MM),
                    grid.y0 + y as f64 * cell,
                );
                outside += usize::from(index > 0);
                Affine::translate(shift) * m.affine
            }
            None => {
                outside += 1;
                let shift = Vec2::new(beside - part.bounds.x0, bed.y0 - part.bounds.y0);
                beside += part.bounds.width() + SHEET_GAP_MM;
                Affine::translate(shift)
            }
        };
        commands.push(Command::transform(part.ids.clone(), affine));
    }
    Ok(Nesting {
        command: Command::Batch { commands },
        parts: parts.len(),
        outside,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommandRegistry, LayerId, NewShape};

    fn project(shapes: Vec<NewShape>) -> Project {
        let mut project = Project::default();
        CommandRegistry::default()
            .execute(&mut project, Command::AddShapes { shapes })
            .unwrap();
        project
    }

    fn run(project: &mut Project, ids: &[ShapeId], options: &NestOptions) -> Nesting {
        let nesting = nest(project, ids, options).unwrap();
        CommandRegistry::default()
            .execute(project, nesting.command.clone())
            .unwrap();
        nesting
    }

    fn rect(w: f64, h: f64) -> NewShape {
        NewShape::rect(LayerId::DEFAULT, 0.0, 0.0, w, h)
    }

    /// Smallest distance is `spacing`, checked by growing one of the two.
    fn check(project: &Project, spacing: f64, margin: f64) {
        let bed = project.bed.rect().inset(-margin).inflate(1e-6, 1e-6);
        let list: Vec<_> = project.shapes().iter().collect();
        for (i, a) in list.iter().enumerate() {
            let b = a.bounding_box();
            assert!(bed.contains_rect(b), "{b:?}");
            let grown = a.region().offset(spacing - 0.02, Join::Round);
            for other in &list[i + 1..] {
                let shared = grown.combine(&other.region(), RegionOp::Intersection);
                assert!(shared.area() < 1e-6, "{} and {}", a.id, other.id);
            }
        }
    }

    #[test]
    fn parts_fit_without_touching() {
        // Stacked at the same place, they would be one part.
        let shapes = (0..20)
            .map(|i| {
                let shape = if i % 3 == 0 {
                    NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 14.0, ry: 9.0 })
                } else {
                    rect(20.0 + f64::from(i), 15.0)
                };
                shape.at(f64::from(i) * 60.0, 400.0)
            })
            .collect();
        let mut project = project(shapes);
        let options = NestOptions::default();
        let nesting = run(&mut project, &[], &options);
        assert_eq!((nesting.parts, nesting.outside), (20, 0));
        check(&project, options.spacing_mm, options.margin_mm);
        let used = project.bounds(&[]).unwrap();
        assert!(used.y1 < 80.0, "not packed: {used:?}");
    }

    #[test]
    fn turning_makes_room() {
        // 180 mm tall, in 190 mm: twelve strips of 20 only stand upright.
        let shapes: Vec<NewShape> = (0..12)
            .map(|i| rect(180.0, 20.0).at(0.0, 500.0 + 30.0 * f64::from(i)))
            .collect();
        let mut turned = project(shapes.clone());
        let options = NestOptions::default();
        assert_eq!(run(&mut turned, &[], &options).outside, 0);
        check(&turned, options.spacing_mm, options.margin_mm);
        let fixed = NestOptions {
            rotate: false,
            ..options
        };
        assert!(nest(&project(shapes), &[], &fixed).unwrap().outside > 0);
    }

    #[test]
    fn small_parts_go_in_holes() {
        use kurbo::{BezPath, Circle, Shape as _};
        let mut ring: BezPath = Circle::new((0.0, 0.0), 90.0).to_path(0.01);
        ring.extend(Circle::new((0.0, 0.0), 70.0).to_path(0.01));
        let small = NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 30.0, ry: 30.0 });
        let mut project = project(vec![
            NewShape::path(LayerId::DEFAULT, ring).at(500.0, 0.0),
            small.at(900.0, 0.0),
        ]);
        // No room beside the ring.
        project.bed.width_mm = 200.0;
        run(&mut project, &[], &NestOptions::default());
        check(&project, 2.0, 5.0);
        let bounds = |i: usize| project.shapes()[i].bounding_box();
        assert!(bounds(0).contains_rect(bounds(1)));
    }

    #[test]
    fn a_plate_keeps_its_holes_and_text() {
        let hole = NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 3.0, ry: 3.0 });
        let mut project = project(vec![
            rect(60.0, 40.0).at(500.0, 300.0),
            hole.at(480.0, 310.0),
            rect(10.0, 10.0).at(700.0, 300.0),
        ]);
        let before = project.shapes()[1].bounding_box().center();
        let plate = project.shapes()[0].bounding_box().center();
        let nesting = run(&mut project, &[], &NestOptions::default());
        assert_eq!(nesting.parts, 2);
        let after = project.shapes()[1].bounding_box().center();
        let moved = project.shapes()[0].bounding_box().center();
        assert!((after.distance(moved) - before.distance(plate)).abs() < 1e-6);
    }

    #[test]
    fn shapes_left_out_of_the_selection_stay_and_are_avoided() {
        let mut project = project(vec![
            NewShape::rect(LayerId::DEFAULT, 0.0, 0.0, 290.0, 100.0),
            rect(50.0, 50.0).at(600.0, 0.0),
        ]);
        let big = project.shapes()[0].bounding_box();
        let id = project.shapes()[1].id;
        run(&mut project, &[id], &NestOptions::default());
        assert_eq!(project.shapes()[0].bounding_box(), big);
        assert!(project.shapes()[1].bounding_box().y0 >= 102.0 - 1e-6);
    }

    #[test]
    fn what_does_not_fit_goes_beside_the_bed() {
        let mut project = project(vec![
            rect(250.0, 180.0).at(0.0, 0.0),
            rect(250.0, 180.0).at(1000.0, 0.0),
            rect(900.0, 10.0).at(0.0, 1000.0),
        ]);
        let nesting = run(&mut project, &[], &NestOptions::default());
        assert_eq!((nesting.parts, nesting.outside), (3, 2));
        let list: Vec<Rect> = project.shapes().iter().map(|s| s.bounding_box()).collect();
        assert!(list[1].x0 > 300.0 && list[2].x0 > 300.0);
        assert!(!overlap(list[1], list[2]));
    }

    #[test]
    fn bad_values_are_refused() {
        let project = project(vec![rect(5.0, 5.0)]);
        for (spacing_mm, margin_mm) in [(-1.0, 0.0), (f64::NAN, 0.0), (1.0, 100.0), (1.0, -5.0)] {
            let options = NestOptions {
                spacing_mm,
                margin_mm,
                rotate: true,
            };
            assert!(nest(&project, &[], &options).is_err());
        }
        assert!(nest(&project, &[ShapeId(99)], &NestOptions::default()).is_err());
        assert!(nest(&Project::default(), &[], &NestOptions::default()).is_err());
    }
}
