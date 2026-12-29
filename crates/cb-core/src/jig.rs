//! A template that holds blank pieces in place: holes cut in a sheet of
//! cardboard that stays on the bed, and the engraving repeated in each hole.

use crate::Command;
use crate::geom::{FillRule, Join, Polyline, Region, RegionOp, flatten};
use crate::layer::LayerId;
use crate::project::Project;
use crate::shape::{NewShape, Shape, ShapeId, ShapeKind, bounds_of};
use kurbo::{Affine, Circle, Point, Rect, Shape as _, Vec2};

pub const MAX_PIECES: u32 = 500;
/// Finger notches are never wider than this.
const NOTCH_MM: f64 = 8.0;

#[derive(Debug, Clone, PartialEq)]
pub struct JigOptions {
    /// Most pieces in each direction. The bed may have room for less.
    pub columns: u32,
    pub rows: u32,
    pub gap_mm: f64,
    pub margin_mm: f64,
    /// Added all around a piece so that it goes in.
    pub play_mm: f64,
    /// Notch to take the piece out with a finger.
    pub notch: bool,
    /// Layer that cuts the holes.
    pub cut: LayerId,
    pub hole_page: String,
    pub piece_page: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Jig {
    pub command: Command,
    /// Holes on the bed.
    pub holes: Region,
    pub columns: u32,
    pub rows: u32,
    /// Drawings that go on the pieces.
    pub engravings: usize,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum JigError {
    #[error("no shape is selected")]
    NothingSelected,
    #[error("draw the outline of a piece first, around its engraving")]
    NoOutline,
    #[error("this piece is larger than the bed")]
    TooLarge,
    #[error("{0} is not a valid value")]
    BadValue(&'static str),
}

/// Outer edge of a shape, without its holes.
fn silhouette(shape: &Shape) -> Region {
    let lines: Vec<Polyline> = shape
        .leaves()
        .iter()
        .filter(|l| !matches!(l.shape.kind, ShapeKind::Image(_) | ShapeKind::Text(_)))
        .flat_map(|l| flatten(&l.path(), 0.02))
        .filter(|l| l.closed)
        .collect();
    let area = Region::from_polylines(&lines, FillRule::NonZero);
    // Holes turn the other way.
    let outer: Vec<Polyline> = area.contours().filter(|c| c.signed_area() > 0.0).collect();
    Region::from_polylines(&outer, FillRule::NonZero)
}

/// The shape that goes around all the others.
fn outline_of<'a>(shapes: &[&'a Shape]) -> Option<(&'a Shape, Region)> {
    let all = bounds_of(shapes.iter().copied())?.inflate(-0.5, -0.5);
    shapes
        .iter()
        .map(|s| (*s, silhouette(s)))
        .filter(|(_, area)| !area.is_empty())
        .filter(|(_, area)| {
            let b = area.to_bezpath().bounding_box();
            b.x0 <= all.x0 && b.y0 <= all.y0 && b.x1 >= all.x1 && b.y1 >= all.y1
        })
        .max_by(|a, b| a.1.area().total_cmp(&b.1.area()))
}

pub fn make(project: &Project, ids: &[ShapeId], o: &JigOptions) -> Result<Jig, JigError> {
    for (name, v, low, high) in [
        ("gap", o.gap_mm, 0.0, 200.0),
        ("margin", o.margin_mm, 0.0, 500.0),
        ("play", o.play_mm, 0.0, 10.0),
        ("columns", f64::from(o.columns), 1.0, 100.0),
        ("rows", f64::from(o.rows), 1.0, 100.0),
    ] {
        if !(low..=high).contains(&v) {
            return Err(JigError::BadValue(name));
        }
    }
    let shapes: Vec<&Shape> = project
        .shapes()
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(AsRef::as_ref)
        .collect();
    if shapes.is_empty() {
        return Err(JigError::NothingSelected);
    }
    let (outline, piece) = outline_of(&shapes).ok_or(JigError::NoOutline)?;
    let mut hole = if o.play_mm > 0.0 {
        piece.offset(o.play_mm, Join::Round)
    } else {
        piece.clone()
    };
    let size = hole.to_bezpath().bounding_box();
    // Between two holes the notch must leave some cardboard.
    let radius = (size.height() * 0.3).min(o.gap_mm - 2.0).min(NOTCH_MM);
    if o.notch && radius >= 2.0 {
        // On the edge at the right, at the height where the piece ends.
        let edge = hole
            .contours()
            .flat_map(|c| c.points)
            .filter(|p| (p.y - size.center().y).abs() < size.height() * 0.25)
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let edge = if edge.is_finite() { edge } else { size.x1 };
        let circle = Circle::new(Point::new(edge, size.center().y), radius);
        let circle = flatten(&circle.to_path(0.01), 0.02);
        let circle = Region::from_polylines(&circle, FillRule::NonZero);
        hole = hole.combine(&circle, RegionOp::Union);
    }
    let size = hole.to_bezpath().bounding_box();
    let bed = project.bed.rect();
    let room = bed.inflate(-o.margin_mm, -o.margin_mm);
    let fits = |room: f64, size: f64, most: u32| -> u32 {
        let count = ((room + o.gap_mm + 1e-6) / (size + o.gap_mm)).floor();
        // Between 0 and a hundred.
        count.clamp(0.0, f64::from(most)) as u32
    };
    let columns = fits(room.width(), size.width(), o.columns);
    let rows = fits(room.height(), size.height(), o.rows);
    if columns == 0 || rows == 0 {
        return Err(JigError::TooLarge);
    }
    let step = Vec2::new(size.width() + o.gap_mm, size.height() + o.gap_mm);
    let total = Vec2::new(
        f64::from(columns) * step.x - o.gap_mm,
        f64::from(rows) * step.y - o.gap_mm,
    );
    let first = Rect::from_center_size(bed.center(), total.to_size());
    let mut holes = Vec::new();
    let mut hole_shapes = Vec::new();
    let mut pieces = Vec::new();
    let path = hole.to_bezpath();
    let others: Vec<&&Shape> = shapes.iter().filter(|s| s.id != outline.id).collect();
    // What is on the layer of the outline was cut with it, like the hole of a
    // key ring: it is shown, not burnt again.
    let done = |s: &Shape| s.layer == outline.layer;
    // Row by row from the top, the way they are read.
    for row in (0..rows).rev() {
        for column in 0..columns {
            let corner = Point::new(
                first.x0 + f64::from(column) * step.x,
                first.y0 + f64::from(row) * step.y,
            );
            let shift = Affine::translate(corner - Point::new(size.x0, size.y0));
            let place = shift * path.clone();
            holes.extend(flatten(&place, 0.02));
            hole_shapes.push(NewShape::path(o.cut, place));
            // The edge of the piece is shown, not burnt.
            let mut edge = NewShape::path(LayerId::Guide1, shift * piece.to_bezpath());
            edge.name.clone_from(&outline.name);
            pieces.push(edge);
            pieces.extend(others.iter().map(|s| NewShape {
                name: s.name.clone(),
                layer: if done(s) { LayerId::Guide1 } else { s.layer },
                transform: (shift * s.affine()).as_coeffs(),
                kind: s.kind.clone(),
            }));
        }
    }
    let command = Command::Batch {
        commands: vec![
            Command::AddPage {
                name: o.hole_page.clone(),
            },
            Command::AddShapes {
                shapes: hole_shapes,
            },
            Command::AddPage {
                name: o.piece_page.clone(),
            },
            Command::AddShapes { shapes: pieces },
            Command::SelectPage {
                index: project.pages.len(),
            },
        ],
    };
    Ok(Jig {
        command,
        holes: Region::from_polylines(&holes, FillRule::NonZero),
        columns,
        rows,
        engravings: others.iter().filter(|s| !done(s)).count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CommandRegistry;

    fn options() -> JigOptions {
        JigOptions {
            columns: 10,
            rows: 10,
            gap_mm: 6.0,
            margin_mm: 5.0,
            play_mm: 0.3,
            notch: true,
            cut: LayerId::Cut(4),
            hole_page: "Holes".into(),
            piece_page: "Pieces".into(),
        }
    }

    fn key_ring() -> (Project, Vec<ShapeId>) {
        let mut project = Project::default();
        (project.bed.width_mm, project.bed.height_mm) = (130.0, 130.0);
        let shapes = vec![
            NewShape::rect(LayerId::Cut(0), 200.0, 10.0, 50.0, 20.0),
            NewShape::rect(LayerId::Cut(1), 215.0, 15.0, 20.0, 8.0),
        ];
        let made = CommandRegistry::default()
            .execute(&mut project, Command::AddShapes { shapes })
            .unwrap();
        (project, made.created)
    }

    #[test]
    fn each_hole_gets_its_engraving_at_the_same_place() {
        let (mut project, ids) = key_ring();
        let jig = make(&project, &ids, &options()).unwrap();
        assert_eq!((jig.columns, jig.rows, jig.engravings), (2, 4, 1));
        CommandRegistry::default()
            .execute(&mut project, jig.command)
            .unwrap();
        assert_eq!((project.pages.len(), project.active_page), (3, 1));
        let holes = &project.pages[1].shapes;
        let pieces = &project.pages[2].shapes;
        assert_eq!((holes.len(), pieces.len()), (8, 16));
        let bed = project.bed.rect();
        for (hole, pair) in holes.iter().zip(pieces.chunks(2)) {
            let (hole, edge, drawing) = (
                hole.bounding_box(),
                pair[0].bounding_box(),
                pair[1].bounding_box(),
            );
            assert!(bed.contains_rect(hole));
            assert_eq!(pair[0].layer, LayerId::Guide1);
            // Same play on the three sides without a notch.
            for gap in [edge.x0 - hole.x0, edge.y0 - hole.y0, hole.y1 - edge.y1] {
                assert!((gap - 0.3).abs() < 0.02, "{gap}");
            }
            assert!(hole.x1 - edge.x1 > 2.0, "no room for a finger");
            let (dx, dy) = (drawing.x0 - edge.x0, drawing.y0 - edge.y0);
            assert!((dx - 15.0).abs() < 1e-6 && (dy - 5.0).abs() < 1e-6);
        }
        for (i, a) in holes.iter().enumerate() {
            for b in &holes[i + 1..] {
                let apart = a.bounding_box().inflate(2.9, 2.9);
                assert!(apart.intersect(b.bounding_box()).area() <= 0.0);
            }
        }
    }

    #[test]
    fn what_cannot_be_done_is_refused() {
        let (project, ids) = key_ring();
        let o = options();
        assert_eq!(make(&project, &[], &o), Err(JigError::NothingSelected));
        let (mut wide, mut bad) = (o.clone(), o.clone());
        wide.margin_mm = 60.0;
        assert_eq!(make(&project, &ids, &wide), Err(JigError::TooLarge));
        bad.play_mm = f64::NAN;
        assert_eq!(make(&project, &ids, &bad), Err(JigError::BadValue("play")));
        // Two parts side by side: none goes around the other.
        let mut project = Project::default();
        let shapes = vec![
            NewShape::rect(LayerId::Cut(0), 0.0, 0.0, 20.0, 20.0),
            NewShape::rect(LayerId::Cut(0), 40.0, 0.0, 20.0, 20.0),
        ];
        let made = CommandRegistry::default()
            .execute(&mut project, Command::AddShapes { shapes })
            .unwrap();
        assert_eq!(make(&project, &made.created, &o), Err(JigError::NoOutline));
    }
}
