//! Cuts a drawing larger than the bed into parts that fit on it.
//!
//! Two ways: one long sheet moved under the laser, with small crosses to line
//! it up again, or several plates glued together afterwards.

use crate::Command;
use crate::geom::{FillRule, Polyline, Region, RegionOp, flatten, polylines_to_bezpath};
use crate::image::ImageData;
use crate::layer::{CutMode, LayerId};
use crate::project::Project;
use crate::shape::{Leaf, NewShape, Shape, ShapeId, ShapeKind, bounds_of};
use kurbo::{Affine, BezPath, Point, Rect, Shape as _, Vec2};

pub const MAX_TILES: usize = 400;
/// Arms of the crosses, from tip to tip.
pub const CROSS_MM: f64 = 5.0;
/// Pixels are made at least this small, so that a cut picture has clean edges.
const PIXEL_MM: f64 = 0.1;
/// Outlines on the outer edge of the drawing belong to its first and last
/// parts.
const EDGE: f64 = 1.0;
const FLAT: f64 = 0.01;
/// Smaller tabs would break.
const SMALLEST_KNOB: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assembly {
    /// One sheet, moved between two parts.
    MoveSheet,
    /// One plate per part, glued edge to edge.
    Straight,
    /// The same, with rounded tabs that lock the plates together.
    Puzzle,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TileOptions {
    pub assembly: Assembly,
    /// Largest part, crosses and tabs included.
    pub width_mm: f64,
    pub height_mm: f64,
    /// Layer of the crosses, or of the edges of the plates.
    pub layer: LayerId,
    /// Name of the new pages, followed by their place.
    pub page_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tiling {
    /// Parts of the drawing, one area each, row by row from the lower left.
    pub cells: Vec<Rect>,
    pub columns: usize,
    pub rows: usize,
    /// Crosses that fall on the drawing itself.
    pub inner_crosses: usize,
    /// Edges between the plates.
    pub joints: BezPath,
    /// Joints without any tab, for want of room.
    pub loose_joints: usize,
    /// How far to push the sheet for the next column and the next row.
    pub step: Vec2,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TileError {
    #[error("there is nothing to cut into parts")]
    Nothing,
    #[error("the drawing already fits in one part")]
    AlreadyFits,
    #[error("the parts are too small")]
    TooSmall,
    #[error("this would make more than {MAX_TILES} parts")]
    TooMany,
}

/// Lines of the grid and what goes on them.
struct Plan<'a> {
    project: &'a Project,
    shapes: Vec<&'a Shape>,
    o: &'a TileOptions,
    xs: Vec<f64>,
    ys: Vec<f64>,
    /// Sheet around which the plates are cut, when the drawing has an outline.
    sheet: Region,
}

fn split(from: f64, to: f64, most: f64) -> Vec<f64> {
    // A hair too much must not add a part.
    let count = ((to - from - 1e-6) / most).ceil().clamp(1.0, 1e4);
    let step = (to - from) / count;
    // At most ten thousand.
    (0..=count as u32)
        .map(|i| from + f64::from(i) * step)
        .collect()
}

fn rect_region(r: Rect) -> Region {
    Region::from_polylines(&flatten(&r.to_path(0.1), 0.1), FillRule::EvenOdd)
}

/// Rounded tab on an edge that goes from `a` to `b`: narrow at its neck, so
/// that it locks. It comes out at the left of the edge.
pub(crate) fn knob(middle: Point, along: Vec2, size: f64) -> Vec<Point> {
    let out = Vec2::new(-along.y, along.x);
    let radius = size / 2.0;
    let neck = radius * 0.62;
    // The circle starts where the neck meets it.
    let rise = (radius * radius - neck * neck).sqrt();
    let center = middle + out * (rise + size * 0.18);
    let start = (-rise).atan2(-neck);
    let sweep = std::f64::consts::TAU - 2.0 * neck.atan2(rise);
    let mut points = vec![middle - along * neck];
    points.extend((0..=28).map(|i| {
        let angle = start - sweep * f64::from(i) / 28.0;
        center + along * (radius * angle.cos()) + out * (radius * angle.sin())
    }));
    points.push(middle + along * neck);
    points
}

impl<'a> Plan<'a> {
    fn new(project: &'a Project, ids: &[ShapeId], o: &'a TileOptions) -> Result<Self, TileError> {
        let shapes: Vec<&Shape> = project
            .shapes()
            .iter()
            .filter(|s| ids.is_empty() || ids.contains(&s.id))
            // Guides are never burnt, so they do not count.
            .filter(|s| s.leaves().iter().any(|l| !l.shape.layer.is_guide_layer()))
            .map(AsRef::as_ref)
            .collect();
        let bounds = bounds_of(shapes.iter().copied()).ok_or(TileError::Nothing)?;
        let (width, height) = (o.width_mm, o.height_mm);
        if !(width.is_finite() && height.is_finite()) {
            return Err(TileError::TooSmall);
        }
        if bounds.width() <= width + 1e-6 && bounds.height() <= height + 1e-6 {
            return Err(TileError::AlreadyFits);
        }
        let mut area = bounds;
        let taken = match o.assembly {
            Assembly::Straight => 0.0,
            // Tabs come out of the plates, on one side of each joint.
            Assembly::Puzzle => Self::knob_height(o),
            Assembly::MoveSheet => {
                let margin = CROSS_MM / 2.0 + 1.0;
                // The crosses go beside the drawing when they can.
                if bounds.width() > width {
                    area = area.inflate(0.0, margin);
                }
                if bounds.height() > height {
                    area = area.inflate(margin, 0.0);
                }
                CROSS_MM
            }
        };
        let (width, height) = (width - taken, height - taken);
        if width < 10.0 || height < 10.0 {
            return Err(TileError::TooSmall);
        }
        let xs = split(area.x0, area.x1, width);
        let ys = split(area.y0, area.y1, height);
        if (xs.len() - 1) * (ys.len() - 1) > MAX_TILES {
            return Err(TileError::TooMany);
        }
        let sheet = Self::outline(project, &shapes, bounds);
        Ok(Self {
            project,
            shapes,
            o,
            xs,
            ys,
            sheet,
        })
    }

    fn knob_size(o: &TileOptions) -> f64 {
        (o.width_mm.min(o.height_mm) * 0.09).clamp(SMALLEST_KNOB, 16.0)
    }

    fn knob_height(o: &TileOptions) -> f64 {
        // Neck, then the whole circle.
        Self::knob_size(o) * 1.1
    }

    /// A part with the tabs that come out of it, to the left and upwards.
    fn footprint(&self, column: usize, row: usize) -> Rect {
        let mut cell = self.cell(column, row);
        if self.o.assembly == Assembly::Puzzle {
            let height = Self::knob_height(self.o);
            if column > 0 {
                cell.x0 -= height;
            }
            if row + 1 < self.rows() {
                cell.y1 += height;
            }
        }
        cell
    }

    /// The part itself when its cutting outline goes all around the drawing.
    fn outline(project: &Project, shapes: &[&Shape], bounds: Rect) -> Region {
        let lines: Vec<Polyline> = shapes
            .iter()
            .flat_map(|s| s.leaves())
            .filter(|l| {
                let line = |l: &crate::CutLayer| l.mode == CutMode::Line && l.is_burned();
                !matches!(l.shape.kind, ShapeKind::Image(_))
                    && project.layer(l.shape.layer).is_some_and(line)
            })
            .flat_map(|l| flatten(&l.path(), 0.05))
            .filter(|l| l.closed)
            .collect();
        let area = Region::from_polylines(&lines, FillRule::EvenOdd);
        let around = area.to_bezpath().bounding_box();
        let covers = !area.is_empty()
            && around.width() > 0.97 * bounds.width()
            && around.height() > 0.97 * bounds.height()
            && area.area() > 0.3 * bounds.area();
        if covers { area } else { rect_region(bounds) }
    }

    fn columns(&self) -> usize {
        self.xs.len() - 1
    }

    fn rows(&self) -> usize {
        self.ys.len() - 1
    }

    fn cell(&self, column: usize, row: usize) -> Rect {
        Rect::new(
            self.xs[column],
            self.ys[row],
            self.xs[column + 1],
            self.ys[row + 1],
        )
    }

    /// Stretches of a joint that lie on the sheet.
    fn on_sheet(&self, a: Point, b: Point) -> Vec<(Point, Point)> {
        clip(
            &Polyline {
                points: vec![a, b],
                closed: false,
            },
            &self.sheet,
        )
        .into_iter()
        .filter_map(|l| Some((*l.points.first()?, *l.points.last()?)))
        .collect()
    }

    /// Line between two plates from `a` to `b`, with its tabs. The tabs come
    /// out at the left.
    fn joint(&self, a: Point, b: Point) -> Vec<Point> {
        let length = a.distance(b);
        let mut points = vec![a];
        if self.o.assembly == Assembly::Puzzle && length > 1e-6 {
            let along = (b - a) / length;
            let size = Self::knob_size(self.o);
            for (from, to) in self.on_sheet(a, b) {
                let room = from.distance(to);
                // Wood is needed on both sides of a tab.
                let size = size.min(room / 2.6);
                if size < SMALLEST_KNOB {
                    continue;
                }
                // At most the length of the joint in millimetres.
                let count = ((room - size) / (size * 4.0)).round().max(1.0);
                for i in 0..count as u32 {
                    let middle = from + along * (room * (f64::from(i) + 0.5) / count);
                    // A hole or an edge nearby would break the tab.
                    let out = Vec2::new(-along.y, along.x) * size;
                    let clear = [0.0, 0.6, 1.2]
                        .iter()
                        .flat_map(|up| [-0.7, 0.0, 0.7].map(|side| (*up, side)))
                        .all(|(up, side)| {
                            let p = middle + out * up + along * (side * size);
                            contains(&self.sheet, p)
                        });
                    if clear {
                        points.extend(knob(middle, along, size));
                    }
                }
            }
        }
        points.push(b);
        points
    }

    /// Area of a part, with the tabs of its neighbours taken out.
    fn area(&self, column: usize, row: usize) -> Region {
        let cell = self.cell(column, row);
        let (right, top) = (column + 1 == self.columns(), row + 1 == self.rows());
        let (x0, x1) = (
            if column == 0 { cell.x0 - EDGE } else { cell.x0 },
            if right { cell.x1 + EDGE } else { cell.x1 },
        );
        let (y0, y1) = (
            if row == 0 { cell.y0 - EDGE } else { cell.y0 },
            if top { cell.y1 + EDGE } else { cell.y1 },
        );
        let whole = Rect::new(x0, y0, x1, y1);
        if self.o.assembly != Assembly::Puzzle {
            return rect_region(whole);
        }
        // Each inner edge is always drawn the same way: upwards or to the
        // right. Walking around, two of them are met backwards.
        let edge = |inner: bool, a: Point, b: Point, back: bool| {
            let mut line = match (inner, back) {
                (false, _) => return vec![a, b],
                (true, false) => self.joint(a, b),
                (true, true) => self.joint(b, a),
            };
            if back {
                line.reverse();
            }
            line
        };
        let (low_left, low_right) = (Point::new(x0, y0), Point::new(x1, y0));
        let (up_left, up_right) = (Point::new(x0, y1), Point::new(x1, y1));
        let mut points = edge(row > 0, low_left, low_right, false);
        points.extend(edge(!right, low_right, up_right, false));
        points.extend(edge(!top, up_right, up_left, true));
        points.extend(edge(column > 0, up_left, low_left, true));
        points.dedup_by(|a, b| a.distance(*b) < 1e-9);
        Region::from_polylines(&[Polyline::closed(points)], FillRule::NonZero)
    }

    /// Joints around a part, on the sheet only.
    fn edges(&self, column: usize, row: usize) -> Vec<Polyline> {
        let cell = self.cell(column, row);
        let mut out = Vec::new();
        let mut add = |a: Point, b: Point| {
            let line = Polyline {
                points: self.joint(a, b),
                closed: false,
            };
            out.extend(clip(&line, &self.sheet));
        };
        let (low_left, low_right) = (Point::new(cell.x0, cell.y0), Point::new(cell.x1, cell.y0));
        let (up_left, up_right) = (Point::new(cell.x0, cell.y1), Point::new(cell.x1, cell.y1));
        if row > 0 {
            add(low_left, low_right);
        }
        if row + 1 < self.rows() {
            add(up_left, up_right);
        }
        if column > 0 {
            add(low_left, up_left);
        }
        if column + 1 < self.columns() {
            add(low_right, up_right);
        }
        out
    }

    /// Places of the crosses on the corners of a part. The outer corners of
    /// the drawing need none.
    fn crosses(&self, column: usize, row: usize) -> Vec<(usize, usize)> {
        let inner = |i: usize, count: usize| i > 0 && i < count;
        [(0, 0), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .map(|(x, y)| (column + x, row + y))
            .filter(|(x, y)| inner(*x, self.columns()) || inner(*y, self.rows()))
            .collect()
    }

    fn cross(&self, (x, y): (usize, usize)) -> BezPath {
        let (p, arm) = (Point::new(self.xs[x], self.ys[y]), CROSS_MM / 2.0);
        let mut path = BezPath::new();
        path.move_to(p - Vec2::new(arm, 0.0));
        path.line_to(p + Vec2::new(arm, 0.0));
        path.move_to(p - Vec2::new(0.0, arm));
        path.line_to(p + Vec2::new(0.0, arm));
        path
    }

    fn tiling(&self) -> Tiling {
        let (columns, rows) = (self.columns(), self.rows());
        let mut joints = BezPath::new();
        for row in 0..rows {
            for column in 0..columns {
                if self.o.assembly != Assembly::MoveSheet {
                    let lines = self.edges(column, row);
                    joints.extend(polylines_to_bezpath(&lines).iter());
                }
            }
        }
        let cells: Vec<Rect> = (0..rows)
            .flat_map(|row| (0..columns).map(move |column| (column, row)))
            .map(|(column, row)| self.cell(column, row))
            .collect();
        let first = cells.first().copied().unwrap_or_default();
        let loose = |a: Point, b: Point| usize::from(self.joint(a, b).len() == 2);
        let mut loose_joints = 0;
        for (i, cell) in cells.iter().enumerate() {
            if self.o.assembly != Assembly::Puzzle {
                break;
            }
            if i % columns + 1 < columns {
                loose_joints += loose(Point::new(cell.x1, cell.y0), Point::new(cell.x1, cell.y1));
            }
            if i / columns + 1 < rows {
                loose_joints += loose(Point::new(cell.x0, cell.y1), Point::new(cell.x1, cell.y1));
            }
        }
        Tiling {
            columns,
            rows,
            inner_crosses: if self.o.assembly == Assembly::MoveSheet {
                (columns - 1) * (rows - 1)
            } else {
                0
            },
            joints,
            loose_joints,
            step: Vec2::new(first.width(), first.height()),
            cells,
        }
    }
}

fn contains(area: &Region, p: Point) -> bool {
    // Outer contours and holes together: even or odd.
    area.contours().filter(|c| c.contains(p)).count() % 2 == 1
}

/// Parts of a line inside an area.
fn clip(line: &Polyline, area: &Region) -> Vec<Polyline> {
    let contours: Vec<Polyline> = area.contours().collect();
    let edges: Vec<(Point, Point)> = contours.iter().flat_map(Polyline::segments).collect();
    let inside = |p: Point| contours.iter().filter(|c| c.contains(p)).count() % 2 == 1;
    let mut out: Vec<Polyline> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let mut whole = true;
    for (a, b) in line.segments() {
        let d = b - a;
        let mut cuts = vec![0.0, 1.0];
        for (p, q) in &edges {
            let e = *q - *p;
            let cross = d.cross(e);
            if cross.abs() < 1e-12 {
                continue;
            }
            let (t, u) = ((*p - a).cross(e) / cross, (*p - a).cross(d) / cross);
            if (-1e-9..=1.0 + 1e-9).contains(&u) && t > 0.0 && t < 1.0 {
                cuts.push(t);
            }
        }
        cuts.sort_by(f64::total_cmp);
        for pair in cuts.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if to - from < 1e-12 {
                continue;
            }
            let (start, end) = (a + d * from, a + d * to);
            if inside(a + d * f64::midpoint(from, to)) {
                if current.is_empty() {
                    current.push(start);
                }
                current.push(end);
            } else {
                whole = false;
                if current.len() > 1 {
                    out.push(Polyline {
                        points: std::mem::take(&mut current),
                        closed: false,
                    });
                }
                current.clear();
            }
        }
    }
    if whole && !line.points.is_empty() {
        return vec![line.clone()];
    }
    if current.len() > 1 {
        // The stretch that goes through the start of a closed line is one.
        let start = line.points.first().copied().unwrap_or_default();
        match out.first_mut() {
            Some(first) if line.closed && first.points[0].distance(start) < 1e-9 => {
                current.extend(first.points.iter().skip(1));
                first.points = current;
            }
            _ => out.push(Polyline {
                points: current,
                closed: false,
            }),
        }
    }
    for l in &mut out {
        l.points.dedup_by(|a, b| a.distance(*b) < 1e-6);
    }
    out.retain(|l| l.points.len() > 1);
    out
}

/// Part of a picture. Each pixel goes to a single part, so that nothing is
/// burnt twice and nothing is left out.
fn crop(
    image: &ImageData,
    pixels: &[u8],
    place: Affine,
    area: &Region,
) -> Option<(ImageData, Affine)> {
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let (px, py) = (
        image.width_mm / f64::from(image.width_px),
        image.height_mm / f64::from(image.height_px),
    );
    let size = place.determinant().abs().sqrt();
    // Large pixels are cut into smaller ones.
    let fine = (px.max(py) * size / PIXEL_MM).ceil().clamp(1.0, 16.0) as usize;
    let (px, py) = (px / fine as f64, py / fine as f64);
    let corner = Point::new(-image.width_mm / 2.0, image.height_mm / 2.0);
    let local = (place.inverse() * area.to_bezpath()).bounding_box();
    let span = |low: f64, high: f64, step: f64, count: usize| {
        let from = (low / step).floor().max(0.0) as usize;
        let to = (high / step).ceil().clamp(0.0, count as f64) as usize;
        from.min(to)..to
    };
    let columns = span(local.x0 - corner.x, local.x1 - corner.x, px, w * fine);
    let rows = span(corner.y - local.y1, corner.y - local.y0, py, h * fine);
    if columns.is_empty() || rows.is_empty() {
        return None;
    }
    let contours: Vec<Polyline> = area.contours().collect();
    let mut out = Vec::with_capacity(columns.len() * rows.len());
    let mut some = false;
    for row in rows.clone() {
        for column in columns.clone() {
            let gray = pixels[row / fine * w + column / fine];
            let middle = Point::new(
                corner.x + (column as f64 + 0.5) * px,
                corner.y - (row as f64 + 0.5) * py,
            );
            let p = place * middle;
            let kept = gray < 255 && contours.iter().filter(|c| c.contains(p)).count() % 2 == 1;
            some |= kept;
            out.push(if kept { gray } else { 255 });
        }
    }
    let (columns_px, rows_px) = (
        u32::try_from(columns.len()).ok()?,
        u32::try_from(rows.len()).ok()?,
    );
    let mut part = ImageData::new(columns_px, rows_px, px, out).filter(|_| some)?;
    part.height_mm = f64::from(rows_px) * py;
    part.dither = image.dither;
    part.line_mm = image.line_mm;
    part.line_angle_deg = image.line_angle_deg;
    let middle = Vec2::new(
        corner.x + (columns.start + columns.end) as f64 / 2.0 * px,
        corner.y - (rows.start + rows.end) as f64 / 2.0 * py,
    );
    Some((part, place * Affine::translate(middle)))
}

/// Same leaf as a shape of its own.
fn alone(leaf: &Leaf<'_>, shift: Affine) -> NewShape {
    NewShape {
        name: leaf.shape.name.clone(),
        layer: leaf.shape.layer,
        transform: (shift * leaf.affine).as_coeffs(),
        kind: leaf.shape.kind.clone(),
    }
}

/// How the drawing would be cut, without doing it.
pub fn plan(project: &Project, ids: &[ShapeId], o: &TileOptions) -> Result<Tiling, TileError> {
    Ok(Plan::new(project, ids, o)?.tiling())
}

/// `A1`, `B1`… The letter is the column, the number the row.
pub fn tile_name(column: usize, row: usize) -> String {
    let mut letters = String::new();
    let mut n = column + 1;
    while n > 0 {
        // Below 26 by construction.
        letters.insert(0, char::from(b'A' + ((n - 1) % 26) as u8));
        n = (n - 1) / 26;
    }
    format!("{letters}{}", row + 1)
}

/// Puts each part on a page of its own, in the middle of the bed. The drawing
/// stays where it is.
pub fn cut_up(
    project: &Project,
    ids: &[ShapeId],
    o: &TileOptions,
) -> Result<(Command, Tiling), TileError> {
    let plan = Plan::new(project, ids, o)?;
    let tiling = plan.tiling();
    let bed = project.bed.rect().center();
    // The settings of a photo look at all of it, so they come first.
    let baked: Vec<Vec<(Leaf<'_>, Rect, Vec<u8>)>> = plan
        .shapes
        .iter()
        .map(|s| {
            s.leaves()
                .into_iter()
                .map(|l| {
                    let pixels = match &l.shape.kind {
                        ShapeKind::Image(image) => image.adjusted_pixels(),
                        _ => Vec::new(),
                    };
                    (l, l.path().bounding_box(), pixels)
                })
                .collect()
        })
        .collect();
    let filled = |layer: LayerId| {
        plan.project
            .layer(layer)
            .is_some_and(|l| l.mode != CutMode::Line)
    };
    let mut commands = Vec::new();
    let mut burnt: Vec<(usize, usize)> = Vec::new();
    for row in 0..plan.rows() {
        for column in 0..plan.columns() {
            let area = plan.area(column, row);
            let reach = area.to_bezpath().bounding_box();
            let shift = Affine::translate(bed - plan.footprint(column, row).center());
            let mut shapes = Vec::new();
            for (leaf, bounds, pixels) in baked.iter().flatten() {
                if bounds.x1 < reach.x0
                    || bounds.x0 > reach.x1
                    || bounds.y1 < reach.y0
                    || bounds.y0 > reach.y1
                {
                    continue;
                }
                if let ShapeKind::Image(image) = &leaf.shape.kind {
                    if let Some((part, place)) = crop(image, pixels, leaf.affine, &area) {
                        let mut shape = alone(leaf, shift);
                        shape.kind = ShapeKind::Image(part);
                        shape.transform = (shift * place).as_coeffs();
                        shapes.push(shape);
                    }
                    continue;
                }
                let lines = flatten(&leaf.path(), FLAT);
                let parts = if filled(leaf.shape.layer) {
                    let ink = Region::from_polylines(&lines, leaf.fill_rule());
                    let part = ink.combine(&area, RegionOp::Intersection);
                    if part.is_empty() {
                        continue;
                    }
                    if (part.area() - ink.area()).abs() < 1e-6 {
                        shapes.push(alone(leaf, shift));
                        continue;
                    }
                    part.contours().collect()
                } else {
                    let parts: Vec<Polyline> = lines.iter().flat_map(|l| clip(l, &area)).collect();
                    if parts == lines && !lines.is_empty() {
                        // Untouched: keep its curves and its texts.
                        shapes.push(alone(leaf, shift));
                        continue;
                    }
                    parts
                };
                if parts.is_empty() {
                    continue;
                }
                let mut shape = NewShape::path(leaf.shape.layer, polylines_to_bezpath(&parts));
                shape.name.clone_from(&leaf.shape.name);
                shape.transform = shift.as_coeffs();
                shapes.push(shape);
            }
            if shapes.is_empty() {
                // Nothing to burn there, so no page and no cross.
                continue;
            }
            if o.assembly == Assembly::MoveSheet {
                for node in plan.crosses(column, row) {
                    // Already on the sheet: shown, to line it up.
                    let seen = burnt.contains(&node);
                    let layer = if seen { LayerId::Guide1 } else { o.layer };
                    let mut cross = NewShape::path(layer, plan.cross(node));
                    cross.name = "+".into();
                    cross.transform = shift.as_coeffs();
                    shapes.push(cross);
                    if !seen {
                        burnt.push(node);
                    }
                }
            } else {
                let lines = plan.edges(column, row);
                if !lines.is_empty() {
                    let mut edge = NewShape::path(o.layer, polylines_to_bezpath(&lines));
                    edge.transform = shift.as_coeffs();
                    shapes.push(edge);
                }
            }
            commands.push(Command::AddPage {
                name: format!("{} {}", o.page_name, tile_name(column, row)),
            });
            commands.push(Command::AddShapes { shapes });
        }
    }
    commands.push(Command::SelectPage {
        index: project.pages.len(),
    });
    Ok((Command::Batch { commands }, tiling))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommandRegistry, CutLayer, DitherMode, TextShape, TextSpec};

    fn project(shapes: Vec<NewShape>) -> Project {
        let mut project = Project::default();
        (project.bed.width_mm, project.bed.height_mm) = (130.0, 130.0);
        let layer = CutLayer {
            mode: CutMode::Fill,
            ..CutLayer::new(LayerId::Cut(1))
        };
        run(&mut project, Command::UpdateLayer { layer });
        run(&mut project, Command::AddShapes { shapes });
        project
    }

    fn run(project: &mut Project, command: Command) {
        CommandRegistry::default()
            .execute(project, command)
            .unwrap();
    }

    fn options(assembly: Assembly) -> TileOptions {
        TileOptions {
            assembly,
            width_mm: 126.0,
            height_mm: 126.0,
            layer: LayerId::Cut(5),
            page_name: "Part".into(),
        }
    }

    fn text(value: &str, height_mm: f64) -> ShapeKind {
        ShapeKind::Text(TextShape {
            spec: TextSpec {
                text: value.into(),
                height_mm,
                ..TextSpec::default()
            },
            outline: BezPath::new(),
        })
    }

    /// Length of the lines and area of the fills on a layer.
    fn measure(project: &Project, pages: &[usize], layer: LayerId) -> (f64, f64) {
        let leaves = pages.iter().flat_map(|i| &project.pages[*i].shapes);
        let (mut length, mut area) = (0.0, 0.0);
        for shape in leaves.filter(|s| s.layer == layer) {
            for leaf in shape.leaves() {
                let lines = flatten(&leaf.path(), 0.01);
                length += lines.iter().map(Polyline::length).sum::<f64>();
                area += Region::from_polylines(&lines, leaf.fill_rule()).area();
            }
        }
        (length, area)
    }

    fn sign() -> Vec<NewShape> {
        let cut = LayerId::Cut(0);
        vec![
            NewShape::rect(cut, 0.0, 0.0, 400.0, 100.0),
            NewShape::new(cut, ShapeKind::Ellipse { rx: 30.0, ry: 20.0 }).at(135.0, 50.0),
            NewShape::new(LayerId::Cut(1), text("Bienvenue", 40.0)).at(20.0, 30.0),
        ]
    }

    #[test]
    fn nothing_is_lost_nor_done_twice() {
        let mut p = project(sign());
        for assembly in [Assembly::MoveSheet, Assembly::Straight, Assembly::Puzzle] {
            let before = p.pages.len();
            let (command, tiling) = cut_up(&p, &[], &options(assembly)).unwrap();
            run(&mut p, command);
            let pages: Vec<usize> = (before..p.pages.len()).collect();
            assert_eq!(pages.len(), 4);
            assert_eq!((tiling.columns, tiling.rows), (4, 1));
            let (line, _) = measure(&p, &pages, LayerId::Cut(0));
            let (whole, _) = measure(&p, &[0], LayerId::Cut(0));
            assert!(
                (line - whole).abs() < 0.1,
                "{assembly:?}: {line} for {whole}"
            );
            let (_, fill) = measure(&p, &pages, LayerId::Cut(1));
            let (_, whole) = measure(&p, &[0], LayerId::Cut(1));
            assert!(
                (fill - whole).abs() < 0.5,
                "{assembly:?}: {fill} for {whole}"
            );
            for page in &p.pages[before..] {
                for shape in &page.shapes {
                    let b = shape.bounding_box();
                    let bed = p.bed.rect();
                    assert!(
                        b.x0 >= bed.x0 && b.y0 >= bed.y0 && b.x1 <= bed.x1 && b.y1 <= bed.y1,
                        "{assembly:?} {b:?}"
                    );
                }
            }
            run(&mut p, Command::SelectPage { index: 0 });
        }
    }

    #[test]
    fn crosses_are_burnt_once_and_shown_at_the_same_place() {
        let mut p = project(sign());
        let (command, tiling) = cut_up(&p, &[], &options(Assembly::MoveSheet)).unwrap();
        run(&mut p, command);
        assert_eq!(tiling.inner_crosses, 0);
        let centers = |page: usize, layer: LayerId| -> Vec<Point> {
            let crosses = p.pages[page].shapes.iter().filter(|s| s.layer == layer);
            crosses.map(|s| s.bounding_box().center()).collect()
        };
        for page in 1..4 {
            let burnt = centers(page, LayerId::Cut(5));
            let shown = centers(page + 1, LayerId::Guide1);
            assert_eq!((burnt.len(), shown.len()), (2, 2));
            for (a, b) in burnt.iter().zip(&shown) {
                // The sheet goes to the left by one step.
                assert!((a.x - tiling.step.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
            }
        }
        // They stay off the drawing: it is 100 mm high.
        let sign = p.pages[2].shapes[0].bounding_box();
        for c in centers(2, LayerId::Cut(5)) {
            assert!(c.y < sign.y0 - 2.5 || c.y > sign.y1 + 2.5);
        }
    }

    #[test]
    fn puzzle_plates_fill_the_sheet_without_overlap() {
        let shapes = vec![NewShape::rect(LayerId::Cut(0), 5.0, 5.0, 300.0, 220.0)];
        let p = project(shapes);
        let o = options(Assembly::Puzzle);
        let plan = Plan::new(&p, &[], &o).unwrap();
        let mut total = Region::default();
        let mut sum = 0.0;
        for row in 0..plan.rows() {
            for column in 0..plan.columns() {
                let area = plan.area(column, row);
                assert_eq!(area.contours().count(), 1);
                let b = area.to_bezpath().bounding_box();
                assert!(b.width() < 126.0 + 2.0 * EDGE && b.height() < 126.0 + 2.0 * EDGE);
                sum += area.area();
                total = total.combine(&area, RegionOp::Union);
            }
        }
        let whole = 302.0 * 222.0;
        assert!((sum - whole).abs() < 0.5 && (total.area() - whole).abs() < 0.5);
        assert!(!plan.tiling().joints.elements().is_empty());
        // Tabs are really there.
        assert_eq!(plan.tiling().loose_joints, 0);
        let straight = Plan::new(&p, &[], &o).unwrap().cell(0, 0);
        let knobs = plan.area(0, 0).contours().next().unwrap().length();
        assert!(knobs > 2.0 * (straight.width() + straight.height()) + 40.0);
    }

    #[test]
    fn a_photo_is_shared_between_the_parts() {
        let pixels: Vec<u8> = (0..100 * 60).map(|i| (i * 7 % 250) as u8).collect();
        let mut image = ImageData::new(100, 60, 2.0, pixels).unwrap();
        image.contrast = 0.2;
        image.dither = DitherMode::Spiral;
        for angle in [0.0, 20.0] {
            let mut shape = NewShape::new(LayerId::Cut(1), ShapeKind::Image(image.clone()));
            shape.transform = Affine::rotate(f64::to_radians(angle)).as_coeffs();
            let mut p = project(vec![shape]);
            let (command, _) = cut_up(&p, &[], &options(Assembly::MoveSheet)).unwrap();
            run(&mut p, command);
            let ink = |pixels: &[u8], area: f64| {
                let sum: f64 = pixels.iter().map(|v| f64::from(255 - v)).sum();
                sum * area
            };
            let whole = ink(&image.adjusted_pixels(), 4.0);
            let mut sum = 0.0;
            for shape in p.pages[1..].iter().flat_map(|p| &p.shapes) {
                if let ShapeKind::Image(part) = &shape.kind {
                    assert_eq!(part.dither, DitherMode::Spiral);
                    let area =
                        part.width_mm * part.height_mm / f64::from(part.width_px * part.height_px);
                    sum += ink(&part.adjusted_pixels(), area);
                }
            }
            assert!(
                (sum / whole - 1.0).abs() < 1e-6,
                "{angle}: {sum} for {whole}"
            );
        }
    }

    #[test]
    fn what_cannot_be_done_is_refused() {
        let p = project(vec![NewShape::rect(
            LayerId::Cut(0),
            0.0,
            0.0,
            100.0,
            100.0,
        )]);
        let mut o = options(Assembly::Straight);
        assert_eq!(plan(&p, &[], &o), Err(TileError::AlreadyFits));
        o.width_mm = 5.0;
        assert_eq!(plan(&p, &[], &o), Err(TileError::TooSmall));
        o.width_mm = f64::NAN;
        assert_eq!(plan(&p, &[], &o), Err(TileError::TooSmall));
        let huge = project(vec![NewShape::rect(LayerId::Cut(0), 0.0, 0.0, 9e3, 9e3)]);
        assert_eq!(
            plan(&huge, &[], &options(Assembly::Straight)),
            Err(TileError::TooMany)
        );
        let empty = project(vec![]);
        assert_eq!(plan(&empty, &[], &o), Err(TileError::Nothing));
        assert_eq!(tile_name(0, 0), "A1");
        assert_eq!(tile_name(27, 2), "AB3");
    }
}
