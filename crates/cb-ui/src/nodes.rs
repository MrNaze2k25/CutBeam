//! Editing the points of a path.

use cb_core::kurbo::{
    BezPath, CubicBez, Line, ParamCurve, ParamCurveNearest, PathEl, PathSeg, Point, QuadBez,
};

/// A point that can be dragged: the end of an element, or one of its handles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Node {
    pub element: usize,
    /// 0 for the end point, then the control points.
    pub handle: u8,
    pub at: Point,
    /// For a handle, the end it belongs to.
    pub owner: Option<Point>,
}

pub fn nodes(path: &BezPath) -> Vec<Node> {
    let mut out = Vec::new();
    let mut last = Point::ZERO;
    for (element, el) in path.elements().iter().enumerate() {
        let mut add = |handle, at, owner| {
            out.push(Node {
                element,
                handle,
                at,
                owner,
            });
        };
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                // The end of a loop lies on its start: show it once.
                if !closes_on_start(path, element) {
                    add(0, p, None);
                }
                last = p;
            }
            PathEl::QuadTo(a, p) => {
                add(1, a, Some(last));
                if !closes_on_start(path, element) {
                    add(0, p, None);
                }
                last = p;
            }
            PathEl::CurveTo(a, b, p) => {
                add(1, a, Some(last));
                add(2, b, Some(p));
                if !closes_on_start(path, element) {
                    add(0, p, None);
                }
                last = p;
            }
            PathEl::ClosePath => {}
        }
    }
    out
}

/// Index of the `MoveTo` that starts the contour of an element.
fn start_of(path: &BezPath, element: usize) -> usize {
    path.elements()[..=element]
        .iter()
        .rposition(|e| matches!(e, PathEl::MoveTo(_)))
        .unwrap_or(0)
}

/// Index of the last drawing element of the contour, and whether it is closed.
fn end_of(path: &BezPath, element: usize) -> (usize, bool) {
    let els = path.elements();
    for (i, el) in els.iter().enumerate().skip(element + 1) {
        match el {
            PathEl::ClosePath => return (i - 1, true),
            PathEl::MoveTo(_) => return (i - 1, false),
            _ => {}
        }
    }
    (els.len() - 1, false)
}

fn closes_on_start(path: &BezPath, element: usize) -> bool {
    let start = start_of(path, element);
    let (end, closed) = end_of(path, element);
    let els = path.elements();
    closed
        && end == element
        && start != element
        && els[start]
            .end_point()
            .zip(els[element].end_point())
            .is_some_and(|(a, b)| a.distance(b) < 1e-9)
}

/// Moves a point. The handles attached to an end follow it.
pub fn move_node(path: &BezPath, node: &Node, to: Point) -> BezPath {
    let mut els = path.elements().to_vec();
    if node.handle > 0 {
        match &mut els[node.element] {
            PathEl::QuadTo(a, _) => *a = to,
            PathEl::CurveTo(a, _, _) if node.handle == 1 => *a = to,
            PathEl::CurveTo(_, b, _) => *b = to,
            _ => {}
        }
        return BezPath::from_vec(els);
    }
    let mut ends = vec![node.element];
    let (last, _) = end_of(path, node.element);
    if start_of(path, node.element) == node.element && closes_on_start(path, last) {
        ends.push(last);
    }
    let delta = to - node.at;
    for index in ends {
        match &mut els[index] {
            PathEl::MoveTo(p) | PathEl::LineTo(p) | PathEl::QuadTo(_, p) => *p = to,
            PathEl::CurveTo(_, b, p) => {
                *b += delta;
                *p = to;
            }
            PathEl::ClosePath => {}
        }
        if let Some(PathEl::CurveTo(a, _, _)) = els.get_mut(index + 1) {
            *a += delta;
        }
    }
    BezPath::from_vec(els)
}

/// Removes an end point. `None` when nothing useful would remain.
pub fn delete_node(path: &BezPath, node: &Node) -> Option<BezPath> {
    if node.handle > 0 {
        return None;
    }
    let mut els = path.elements().to_vec();
    let start = start_of(path, node.element);
    let (end, closed) = end_of(path, node.element);
    if end - start < 2 {
        // Two points left: the whole contour goes.
        els.drain(start..=end + usize::from(closed));
        return (els.len() > 1).then(|| BezPath::from_vec(els));
    }
    if node.element == start {
        let next = els[start + 1].end_point()?;
        if closes_on_start(path, end) {
            // The loop now ends on its new start.
            els[end] = PathEl::LineTo(next);
        }
        els[start] = PathEl::MoveTo(next);
        els.remove(start + 1);
    } else {
        els.remove(node.element);
    }
    Some(BezPath::from_vec(els))
}

/// Segments with the index of the element that draws them.
fn segments(path: &BezPath) -> Vec<(usize, PathSeg)> {
    let mut out = Vec::new();
    let mut start = Point::ZERO;
    let mut last = Point::ZERO;
    for (i, el) in path.elements().iter().enumerate() {
        let segment = match *el {
            PathEl::MoveTo(p) => {
                start = p;
                last = p;
                continue;
            }
            PathEl::LineTo(p) => PathSeg::Line(Line::new(last, p)),
            PathEl::QuadTo(a, p) => PathSeg::Quad(QuadBez::new(last, a, p)),
            PathEl::CurveTo(a, b, p) => PathSeg::Cubic(CubicBez::new(last, a, b, p)),
            PathEl::ClosePath => PathSeg::Line(Line::new(last, start)),
        };
        last = segment.end();
        if segment.start().distance(last) > 1e-9 || !matches!(segment, PathSeg::Line(_)) {
            out.push((i, segment));
        }
    }
    out
}

/// Nearest segment: element, position on it, distance.
pub fn nearest_segment(path: &BezPath, p: Point) -> Option<(usize, f64, f64)> {
    segments(path)
        .into_iter()
        .map(|(i, s)| {
            let near = s.nearest(p, 1e-3);
            (i, near.t, near.distance_sq.sqrt())
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

fn element(segment: PathSeg) -> PathEl {
    match segment {
        PathSeg::Line(l) => PathEl::LineTo(l.p1),
        PathSeg::Quad(q) => PathEl::QuadTo(q.p1, q.p2),
        PathSeg::Cubic(c) => PathEl::CurveTo(c.p1, c.p2, c.p3),
    }
}

/// Adds a point on a segment without changing its shape.
pub fn insert_node(path: &BezPath, at: usize, t: f64) -> Option<BezPath> {
    let (_, segment) = segments(path).into_iter().find(|(i, _)| *i == at)?;
    let first = element(segment.subsegment(0.0..t));
    let mut els = path.elements().to_vec();
    if !matches!(els[at], PathEl::ClosePath) {
        els[at] = element(segment.subsegment(t..1.0));
    }
    els.insert(at, first);
    Some(BezPath::from_vec(els))
}

/// Turns a straight segment into a curve, or a curve into a straight segment.
pub fn toggle_curve(path: &BezPath, at: usize) -> Option<BezPath> {
    let (_, segment) = segments(path).into_iter().find(|(i, _)| *i == at)?;
    let (a, b) = (segment.start(), segment.end());
    let new = match segment {
        PathSeg::Line(_) => PathEl::CurveTo(a.lerp(b, 1.0 / 3.0), a.lerp(b, 2.0 / 3.0), b),
        _ => PathEl::LineTo(b),
    };
    let mut els = path.elements().to_vec();
    if matches!(els[at], PathEl::ClosePath) {
        els.insert(at, new);
    } else {
        els[at] = new;
    }
    Some(BezPath::from_vec(els))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cb_core::kurbo::Shape;

    fn square() -> BezPath {
        BezPath::from_svg("M0 0L10 0L10 10L0 10Z").unwrap()
    }

    #[test]
    fn ends_and_handles_move() {
        let path = square();
        assert_eq!(nodes(&path).len(), 4);
        let moved = move_node(&path, &nodes(&path)[2], Point::new(20.0, 20.0));
        assert_eq!(moved.area().abs(), 200.0);

        let curve = BezPath::from_svg("M0 0C1 5 9 5 10 0C11 -5 19 -5 20 0").unwrap();
        let list = nodes(&curve);
        let end = list
            .iter()
            .find(|n| n.element == 1 && n.handle == 0)
            .unwrap();
        let moved = move_node(&curve, end, Point::new(10.0, 1.0));
        let expected = BezPath::from_svg("M0 0C1 5 9 6 10 1C11 -4 19 -5 20 0").unwrap();
        assert_eq!(moved, expected);
    }

    #[test]
    fn loops_that_repeat_their_start_stay_closed() {
        let path = BezPath::from_svg("M0 0L10 0L10 10L0 0Z").unwrap();
        let list = nodes(&path);
        assert_eq!(list.len(), 3);
        let moved = move_node(&path, &list[0], Point::new(-5.0, 0.0));
        assert_eq!(moved.elements()[3], PathEl::LineTo(Point::new(-5.0, 0.0)));
        let less = delete_node(
            &BezPath::from_svg("M0 0L10 0L10 10L0 10L0 0Z").unwrap(),
            &list[0],
        );
        assert_eq!(less.unwrap().area().abs(), 50.0);
    }

    #[test]
    fn inserting_keeps_the_shape() {
        for d in ["M0 0L10 0L10 10L0 10Z", "M0 0C0 10 10 10 10 0Z"] {
            let path = BezPath::from_svg(d).unwrap();
            for (at, _) in segments(&path) {
                let more = insert_node(&path, at, 0.3).unwrap();
                assert_eq!(
                    nodes(&more).iter().filter(|n| n.handle == 0).count(),
                    1 + nodes(&path).iter().filter(|n| n.handle == 0).count()
                );
                assert!((more.area() - path.area()).abs() < 1e-9, "{d} {at}");
                let curved = toggle_curve(&path, at).unwrap();
                assert_ne!(curved, path);
            }
        }
    }

    #[test]
    fn deleting_ends_with_nothing() {
        let mut path = square();
        for left in [3, 2] {
            path = delete_node(&path, &nodes(&path)[0]).unwrap();
            assert_eq!(nodes(&path).len(), left);
        }
        assert_eq!(delete_node(&path, &nodes(&path)[0]), None);
    }

    #[test]
    fn nearest_finds_the_closing_edge() {
        let (at, t, distance) = nearest_segment(&square(), Point::new(-1.0, 5.0)).unwrap();
        assert_eq!(at, 4);
        assert!((t - 0.5).abs() < 1e-6 && (distance - 1.0).abs() < 1e-6);
    }
}
