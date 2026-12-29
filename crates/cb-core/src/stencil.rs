//! Bridges that hold the middle of the letters of a stencil.

use crate::geom::{FillRule, Polyline, Region, RegionOp};
use kurbo::{Point, Rect, Shape as _};

/// Same area with a bridge over and under each hole, `width_mm` wide. `None`
/// when nothing would fall out.
pub fn bridged(area: &Region, width_mm: f64) -> Option<Region> {
    if !(0.1..=100.0).contains(&width_mm) {
        return None;
    }
    let mut out = area.clone();
    let mut around = Rect::ZERO;
    let mut found = false;
    // Each outline comes before its own holes.
    for contour in area.contours() {
        let bounds = contour.to_bezpath().bounding_box();
        if contour.signed_area() > 0.0 {
            around = bounds;
            continue;
        }
        let half = width_mm.min(bounds.width() * 0.8) / 2.0;
        let (x, low, high) = (bounds.center().x, around.y0 - 1.0, around.y1 + 1.0);
        let bar = Polyline::closed(vec![
            Point::new(x - half, low),
            Point::new(x + half, low),
            Point::new(x + half, high),
            Point::new(x - half, high),
        ]);
        let bar = Region::from_polylines(&[bar], FillRule::NonZero);
        out = out.combine(&bar, RegionOp::Difference);
        found = true;
    }
    (found && !out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::flatten;

    #[test]
    fn nothing_falls_out_of_a_stencil() {
        let ring = |x: f64| {
            let path = Rect::new(x, 0.0, x + 20.0, 30.0).to_path(0.1);
            let hole = Rect::new(x + 5.0, 5.0, x + 15.0, 25.0).to_path(0.1);
            [flatten(&path, 0.1), flatten(&hole, 0.1)].concat()
        };
        let lines = [ring(0.0), ring(40.0)].concat();
        let area = Region::from_polylines(&lines, FillRule::EvenOdd);
        let made = bridged(&area, 2.0).unwrap();
        assert!(made.contours().all(|c| c.signed_area() > 0.0));
        // Two bridges of 2 by 5 mm for each letter.
        assert!((area.area() - made.area() - 40.0).abs() < 0.01);
        assert!(bridged(&made, 2.0).is_none() && bridged(&area, f64::NAN).is_none());
    }
}
