//! Cuts a rectangle into jigsaw pieces.

use crate::geom::{Polyline, polylines_to_bezpath};
use crate::tiles::knob;
use kurbo::{BezPath, Point, Rect};

/// Smaller pieces break and get lost.
const SMALLEST_MM: f64 = 12.0;
const MOST: f64 = 60.0;

/// Columns and rows for pieces of about `piece_mm`.
pub fn grid(area: Rect, piece_mm: f64) -> Option<(u32, u32)> {
    let count = |size: f64| (size / piece_mm).round().clamp(1.0, MOST);
    let (x, y) = (count(area.width()), count(area.height()));
    let small = (area.width() / x).min(area.height() / y);
    // At most sixty each way.
    (small >= SMALLEST_MM && x * y > 1.0).then_some((x as u32, y as u32))
}

/// Cuts between the pieces, then the edge of the puzzle.
pub fn puzzle(area: Rect, piece_mm: f64) -> Option<BezPath> {
    let (columns, rows) = grid(area, piece_mm)?;
    let (dx, dy) = (
        area.width() / f64::from(columns),
        area.height() / f64::from(rows),
    );
    let size = dx.min(dy) * 0.3;
    // Tabs go one way or the other, always the same for a given place.
    let turned = |a: u32, b: u32| (a * 7 + b * 13 + a * b * 5) % 11 < 5;
    let line = |from: Point, to: Point, count: u32, index: u32| {
        let along = (to - from).normalize();
        let step = from.distance(to) / f64::from(count);
        let mut points = vec![from];
        for i in 0..count {
            let middle = from + along * (step * (f64::from(i) + 0.5));
            if turned(index, i) {
                points.extend(knob(middle, along, size));
            } else {
                points.extend(knob(middle, -along, size).into_iter().rev());
            }
        }
        points.push(to);
        Polyline {
            points,
            closed: false,
        }
    };
    let mut lines = Vec::new();
    for i in 1..columns {
        let x = area.x0 + dx * f64::from(i);
        lines.push(line(
            Point::new(x, area.y0),
            Point::new(x, area.y1),
            rows,
            i,
        ));
    }
    for i in 1..rows {
        let y = area.y0 + dy * f64::from(i);
        let ends = (Point::new(area.x0, y), Point::new(area.x1, y));
        lines.push(line(ends.0, ends.1, columns, i + 100));
    }
    lines.push(Polyline::closed(vec![
        Point::new(area.x0, area.y0),
        Point::new(area.x1, area.y0),
        Point::new(area.x1, area.y1),
        Point::new(area.x0, area.y1),
    ]));
    Some(polylines_to_bezpath(&lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::flatten;
    use kurbo::Shape as _;

    #[test]
    fn cuts_only_meet_at_the_corners_of_the_pieces() {
        let area = Rect::new(10.0, 5.0, 110.0, 85.0);
        assert_eq!(grid(area, 20.0), Some((5, 4)));
        let path = puzzle(area, 20.0).unwrap();
        let b = path.bounding_box();
        assert!((b.width() - 100.0).abs() < 1e-6 && (b.height() - 80.0).abs() < 1e-6);
        let lines = flatten(&path, 0.01);
        assert_eq!(lines.len(), 4 + 3 + 1);
        for upright in &lines[..4] {
            for flat in &lines[4..7] {
                let mut meets = 0;
                for (a, b) in upright.segments() {
                    for (c, d) in flat.segments() {
                        let (r, s) = (b - a, d - c);
                        let cross = r.cross(s);
                        let (t, u) = ((c - a).cross(s) / cross, (c - a).cross(r) / cross);
                        meets += usize::from(
                            cross != 0.0 && (0.0..1.0).contains(&t) && (0.0..1.0).contains(&u),
                        );
                    }
                }
                assert_eq!(meets, 1);
            }
        }
    }

    #[test]
    fn small_or_strange_areas_are_refused() {
        assert!(puzzle(Rect::new(0.0, 0.0, 10.0, 10.0), 20.0).is_none());
        assert!(puzzle(Rect::new(0.0, 0.0, 100.0, 100.0), f64::NAN).is_none());
    }
}
