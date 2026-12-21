//! Polyline geometry: flattening, boolean operations and contour offsets.

use i_overlay::core::fill_rule::FillRule as RawFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};
use kurbo::{BezPath, PathEl, Point};

/// Largest gap between a curve and its polyline, for machining and booleans.
pub const DEFAULT_TOLERANCE_MM: f64 = 0.01;

type RawContour = Vec<[f64; 2]>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Polyline {
    pub points: Vec<Point>,
    /// The last point joins the first one, which is not repeated.
    pub closed: bool,
}

impl Polyline {
    pub fn closed(points: Vec<Point>) -> Self {
        Self {
            points,
            closed: true,
        }
    }

    /// Every edge, including the closing one.
    pub fn segments(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let closing = if self.closed && self.points.len() > 1 {
            self.points
                .last()
                .copied()
                .zip(self.points.first().copied())
        } else {
            None
        };
        self.points.windows(2).map(|w| (w[0], w[1])).chain(closing)
    }

    pub fn length(&self) -> f64 {
        self.segments().map(|(a, b)| a.distance(b)).sum()
    }

    /// Positive when the contour turns counterclockwise.
    pub fn signed_area(&self) -> f64 {
        if !self.closed {
            return 0.0;
        }
        self.segments()
            .map(|(a, b)| a.x * b.y - b.x * a.y)
            .sum::<f64>()
            / 2.0
    }

    pub fn to_bezpath(&self) -> BezPath {
        let mut path = BezPath::new();
        for (i, p) in self.points.iter().enumerate() {
            if i == 0 {
                path.move_to(*p);
            } else {
                path.line_to(*p);
            }
        }
        if self.closed && !self.points.is_empty() {
            path.close_path();
        }
        path
    }

    /// Distance from `target` to the nearest edge, and how far along it lies.
    pub fn nearest(&self, target: Point) -> Option<(f64, f64)> {
        let mut best: Option<(f64, f64)> = None;
        let mut walked = 0.0;
        for (a, b) in self.segments() {
            let edge = b - a;
            let len2 = edge.hypot2();
            let t = if len2 > 0.0 {
                ((target - a).dot(edge) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (a + edge * t).distance(target);
            let len = len2.sqrt();
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, walked + t * len));
            }
            walked += len;
        }
        best
    }

    /// Even-odd test. Open polylines contain nothing.
    pub fn contains(&self, p: Point) -> bool {
        self.closed
            && self
                .segments()
                .filter(|(a, b)| {
                    (a.y > p.y) != (b.y > p.y)
                        && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x
                })
                .count()
                % 2
                == 1
    }
}

pub fn is_finite_path(path: &BezPath) -> bool {
    path.elements().iter().all(|el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => p.is_finite(),
        PathEl::QuadTo(a, b) => a.is_finite() && b.is_finite(),
        PathEl::CurveTo(a, b, c) => a.is_finite() && b.is_finite() && c.is_finite(),
        PathEl::ClosePath => true,
    })
}

/// Splits a path into polylines. Points closer than a nanometre are merged and
/// contours without length are dropped.
pub fn flatten(path: &BezPath, tolerance: f64) -> Vec<Polyline> {
    if !is_finite_path(path) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut current = Polyline::default();
    kurbo::flatten(path.iter(), tolerance.max(1e-4), |el| match el {
        PathEl::MoveTo(p) => {
            push_contour(&mut out, std::mem::take(&mut current));
            current.points.push(p);
        }
        PathEl::LineTo(p) => {
            if current.points.last().is_none_or(|q| q.distance(p) > 1e-6) {
                current.points.push(p);
            }
        }
        PathEl::ClosePath => {
            let start = current.points.first().copied();
            current.closed = true;
            push_contour(&mut out, std::mem::take(&mut current));
            // A path may go on from the closed contour's start.
            current.points.extend(start);
        }
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
    push_contour(&mut out, current);
    out
}

fn push_contour(out: &mut Vec<Polyline>, mut line: Polyline) {
    if let (Some(first), Some(last)) = (line.points.first(), line.points.last())
        && line.points.len() > 2
        && first.distance(*last) < 1e-6
    {
        line.points.pop();
        line.closed = true;
    }
    if line.points.len() < 3 {
        line.closed = false;
    }
    if line.points.len() >= 2 {
        out.push(line);
    }
}

pub fn polylines_to_bezpath(lines: &[Polyline]) -> BezPath {
    let mut path = BezPath::new();
    for line in lines {
        path.extend(line.to_bezpath().iter());
    }
    path
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    EvenOdd,
    NonZero,
}

impl From<FillRule> for RawFill {
    fn from(rule: FillRule) -> Self {
        match rule {
            FillRule::EvenOdd => RawFill::EvenOdd,
            FillRule::NonZero => RawFill::NonZero,
        }
    }
}

/// A clean area: outer contours counterclockwise, holes clockwise, no
/// self-intersection. Each region is one outer contour followed by its holes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Region {
    shapes: Vec<Vec<RawContour>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionOp {
    Union,
    Difference,
    Intersection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Round,
    Miter,
    Bevel,
}

impl Region {
    /// Open polylines have no inside and are ignored.
    pub fn from_polylines(lines: &[Polyline], rule: FillRule) -> Self {
        let contours: Vec<RawContour> = lines
            .iter()
            .filter(|l| l.closed && l.points.iter().all(|p| p.is_finite()))
            .map(|l| l.points.iter().map(|p| [p.x, p.y]).collect())
            .collect();
        if contours.is_empty() {
            return Self::default();
        }
        Self {
            shapes: contours.simplify_shape(rule.into()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    pub fn combine(&self, other: &Region, op: RegionOp) -> Region {
        match (self.is_empty(), other.is_empty(), op) {
            (true, _, RegionOp::Union) => return other.clone(),
            (_, true, RegionOp::Union | RegionOp::Difference) => return self.clone(),
            (true, ..) | (_, true, RegionOp::Intersection) => return Region::default(),
            _ => {}
        }
        let rule = match op {
            RegionOp::Union => OverlayRule::Union,
            RegionOp::Difference => OverlayRule::Difference,
            RegionOp::Intersection => OverlayRule::Intersect,
        };
        Region {
            shapes: self.shapes.overlay(&other.shapes, rule, RawFill::NonZero),
        }
    }

    /// Grows the area by `distance`, or shrinks it when negative.
    pub fn offset(&self, distance: f64, join: Join) -> Region {
        if self.is_empty() || !distance.is_finite() {
            return Region::default();
        }
        if distance == 0.0 {
            return self.clone();
        }
        let join = match join {
            Join::Round => {
                // Angle whose chord stays within 0.01 mm of the arc.
                let ratio = (DEFAULT_TOLERANCE_MM / distance.abs()).min(0.5);
                LineJoin::Round((8.0 * ratio).sqrt().clamp(0.05, 0.8))
            }
            Join::Miter => LineJoin::Miter(0.35),
            Join::Bevel => LineJoin::Bevel,
        };
        Region {
            shapes: self
                .shapes
                .outline(&OutlineStyle::new(distance).line_join(join)),
        }
    }

    pub fn area(&self) -> f64 {
        self.contours().map(|c| c.signed_area()).sum()
    }

    pub fn contours(&self) -> impl Iterator<Item = Polyline> + '_ {
        self.shapes
            .iter()
            .flatten()
            .map(|c| Polyline::closed(c.iter().map(|p| Point::new(p[0], p[1])).collect()))
    }

    pub fn to_bezpath(&self) -> BezPath {
        polylines_to_bezpath(&self.contours().collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Circle, Rect, Shape};

    fn region(rect: Rect) -> Region {
        Region::from_polylines(&flatten(&rect.to_path(0.01), 0.01), FillRule::EvenOdd)
    }

    #[test]
    fn square_length_and_area() {
        let lines = flatten(&Rect::new(0.0, 0.0, 20.0, 20.0).to_path(0.01), 0.01);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].closed);
        assert_eq!(lines[0].points.len(), 4);
        assert!((lines[0].length() - 80.0).abs() < 1e-9);
        assert!((lines[0].signed_area().abs() - 400.0).abs() < 1e-9);
        assert!(lines[0].contains(Point::new(10.0, 10.0)));
        assert!(!lines[0].contains(Point::new(21.0, 10.0)));
    }

    #[test]
    fn circle_flattening_respects_tolerance() {
        let lines = flatten(&Circle::new((0.0, 0.0), 10.0).to_path(1e-4), 0.01);
        assert!((lines[0].length() - 20.0 * std::f64::consts::PI).abs() < 0.1);
    }

    #[test]
    fn booleans_have_the_expected_area() {
        let a = region(Rect::new(0.0, 0.0, 10.0, 10.0));
        let b = region(Rect::new(5.0, 0.0, 15.0, 10.0));
        for (op, area) in [
            (RegionOp::Union, 150.0),
            (RegionOp::Difference, 50.0),
            (RegionOp::Intersection, 50.0),
        ] {
            let got = a.combine(&b, op).area();
            assert!((got - area).abs() < 1e-3, "{op:?}: {got}");
        }
    }

    #[test]
    fn offset_handles_holes_and_collapse() {
        let ring = region(Rect::new(0.0, 0.0, 20.0, 20.0)).combine(
            &region(Rect::new(5.0, 5.0, 15.0, 15.0)),
            RegionOp::Difference,
        );
        assert!((ring.area() - 300.0).abs() < 1e-3);
        // The outside moves in and the hole grows.
        let thin = ring.offset(-1.0, Join::Miter);
        assert!(
            (thin.area() - (324.0 - 144.0)).abs() < 1e-2,
            "{}",
            thin.area()
        );
        assert!(ring.offset(-3.0, Join::Miter).is_empty());
        let round = region(Rect::new(0.0, 0.0, 10.0, 10.0)).offset(1.0, Join::Round);
        let exact = 100.0 + 40.0 + std::f64::consts::PI;
        assert!((round.area() - exact).abs() < 0.05, "{}", round.area());
    }

    #[test]
    fn degenerate_input_never_panics() {
        let mut nan = BezPath::new();
        nan.move_to((f64::NAN, 0.0));
        nan.line_to((1.0, 1.0));
        assert!(flatten(&nan, 0.01).is_empty());
        assert!(flatten(&BezPath::new(), 0.01).is_empty());
        let flat = Polyline::closed(vec![
            Point::ZERO,
            Point::new(5.0, 0.0),
            Point::new(9.0, 0.0),
        ]);
        let r = Region::from_polylines(&[flat], FillRule::EvenOdd);
        assert!(r.is_empty() && r.offset(1.0, Join::Round).is_empty());
        assert!(
            region(Rect::new(0.0, 0.0, 1.0, 1.0))
                .offset(f64::NAN, Join::Round)
                .is_empty()
        );
    }
}
