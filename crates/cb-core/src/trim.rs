//! Scissors: removes the stretch of an outline between two crossings.
//!
//! Outlines keep their curves. Crossings are looked for on short straight
//! pieces, then placed exactly on the curves.

use crate::project::Project;
use crate::shape::{Shape, ShapeId, ShapeKind};
use kurbo::{
    BezPath, CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveDeriv, ParamCurveNearest,
    PathEl, PathSeg, Point, QuadBez, Rect, Vec2,
};
use std::cell::OnceCell;

/// Lines that end this close to another one touch it.
const TOUCH_MM: f64 = 0.005;
/// Ends this close are the same point.
const SAME_MM: f64 = 0.01;
/// Gap between a curve and its straight pieces.
const FLAT_MM: f64 = 0.002;

/// One line of a shape, on the bed.
#[derive(Debug, Clone)]
struct Contour {
    segs: Vec<PathSeg>,
    closed: bool,
}

/// Short straight part of a contour, from `u0` to `u1`. A position `u` is the
/// number of a segment plus the way along it.
#[derive(Debug, Clone, Copy)]
struct Piece {
    a: Point,
    b: Point,
    u0: f64,
    u1: f64,
}

impl Piece {
    fn bounds(&self) -> Rect {
        Rect::from_points(self.a, self.b).inflate(TOUCH_MM, TOUCH_MM)
    }

    fn position(&self, part: f64) -> f64 {
        self.u0 + (self.u1 - self.u0) * part
    }
}

impl Contour {
    /// `None` for a line without length.
    fn new(mut segs: Vec<PathSeg>, closed: bool) -> Option<Self> {
        segs.retain(|s| s.arclen(1e-4) > 1e-6);
        let (first, last) = (segs.first()?, segs.last()?);
        let meets = segs.len() > 1 && first.start().distance(last.end()) < 1e-6;
        Some(Self {
            closed: closed || meets,
            segs,
        })
    }

    fn all(path: &BezPath) -> Vec<Self> {
        let mut out = Vec::new();
        let mut current = Vec::new();
        let (mut start, mut last) = (Point::ZERO, Point::ZERO);
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    out.extend(Self::new(std::mem::take(&mut current), false));
                    (start, last) = (p, p);
                }
                PathEl::LineTo(p) => {
                    current.push(PathSeg::Line(Line::new(last, p)));
                    last = p;
                }
                PathEl::QuadTo(a, p) => {
                    current.push(PathSeg::Quad(QuadBez::new(last, a, p)));
                    last = p;
                }
                PathEl::CurveTo(a, b, p) => {
                    current.push(PathSeg::Cubic(CubicBez::new(last, a, b, p)));
                    last = p;
                }
                PathEl::ClosePath => {
                    current.push(PathSeg::Line(Line::new(last, start)));
                    out.extend(Self::new(std::mem::take(&mut current), true));
                    last = start;
                }
            }
        }
        out.extend(Self::new(current, false));
        out
    }

    fn end(&self) -> f64 {
        self.segs.len() as f64
    }

    fn place(&self, u: f64) -> (usize, f64) {
        let index = (u.max(0.0).floor() as usize).min(self.segs.len() - 1);
        (index, (u - index as f64).clamp(0.0, 1.0))
    }

    fn point(&self, u: f64) -> Point {
        let (index, t) = self.place(u);
        self.segs[index].eval(t)
    }

    fn pieces(&self) -> Vec<Piece> {
        let mut out = Vec::new();
        for (index, seg) in self.segs.iter().enumerate() {
            let count = piece_count(seg);
            for i in 0..count {
                let t = |i: usize| i as f64 / count as f64;
                out.push(Piece {
                    a: seg.eval(t(i)),
                    b: seg.eval(t(i + 1)),
                    u0: index as f64 + t(i),
                    u1: index as f64 + t(i + 1),
                });
            }
        }
        out
    }

    fn nearest(&self, p: Point) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        for (index, seg) in self.segs.iter().enumerate() {
            let near = seg.nearest(p, 1e-4);
            if near.distance_sq < best.0 {
                best = (near.distance_sq, index as f64 + near.t);
            }
        }
        (best.0.sqrt(), best.1)
    }

    /// Length from one position to another, forwards.
    fn length(&self, from: f64, to: f64) -> f64 {
        self.between(from, to).iter().map(|s| s.arclen(1e-4)).sum()
    }

    /// Segments from one position to another. A loop goes on past its start.
    fn between(&self, from: f64, to: f64) -> Vec<PathSeg> {
        let mut out = Vec::new();
        let mut add = |from: f64, to: f64| {
            for (index, seg) in self.segs.iter().enumerate() {
                let base = index as f64;
                let (a, b) = ((from - base).max(0.0), (to - base).min(1.0));
                if b - a > 1e-9 {
                    out.push(seg.subsegment(a..b));
                }
            }
        };
        if to >= from {
            add(from, to);
        } else {
            add(from, self.end());
            add(0.0, to);
        }
        out
    }

    /// Sorted, without the ends of an open line nor two names of one place.
    fn tidy(&self, mut cuts: Vec<f64>) -> Vec<f64> {
        cuts.sort_by(f64::total_cmp);
        let mut out: Vec<f64> = Vec::new();
        for u in cuts {
            let close = out
                .last()
                .is_some_and(|last| self.length(*last, u) < SAME_MM);
            let edge = !self.closed
                && (self.length(0.0, u) < SAME_MM || self.length(u, self.end()) < SAME_MM);
            if !close && !edge {
                out.push(u);
            }
        }
        if self.closed
            && out.len() > 1
            && let (Some(first), Some(last)) = (out.first().copied(), out.last().copied())
            && self.length(last, self.end()) + self.length(0.0, first) < SAME_MM
        {
            out.pop();
        }
        out
    }

    fn reversed(&self) -> Self {
        Self {
            segs: self.segs.iter().rev().map(PathSeg::reverse).collect(),
            closed: self.closed,
        }
    }

    fn ends(&self) -> Option<(Point, Point)> {
        Some((self.segs.first()?.start(), self.segs.last()?.end()))
    }

    /// Both lines as one, when they touch by their ends at a place in `at`.
    fn join(&self, other: &Self, at: &[Point]) -> Option<Self> {
        if self.closed || other.closed {
            return None;
        }
        let (a0, a1) = self.ends()?;
        let (b0, b1) = other.ends()?;
        let meets = |p: Point, q: Point| {
            p.distance(q) < SAME_MM && at.iter().any(|a| a.distance(p) < SAME_MM)
        };
        let (first, second) = if meets(a1, b0) {
            (self.clone(), other.clone())
        } else if meets(a1, b1) {
            (self.clone(), other.reversed())
        } else if meets(a0, b1) {
            (other.clone(), self.clone())
        } else if meets(a0, b0) {
            (self.reversed(), other.clone())
        } else {
            return None;
        };
        let mut segs = first.segs;
        segs.extend(second.segs);
        let (start, end) = (segs.first()?.start(), segs.last()?.end());
        Some(Self {
            closed: start.distance(end) < SAME_MM,
            segs,
        })
    }
}

/// The gap shrinks with the square of the number of pieces.
fn piece_count(seg: &PathSeg) -> usize {
    if let PathSeg::Line(_) = seg {
        return 1;
    }
    let c = seg.to_cubic();
    let chord = Line::new(c.p0, c.p3);
    let far = |p: Point| chord.nearest(p, 1e-6).distance_sq.sqrt();
    let bulge = far(c.p1).max(far(c.p2));
    (bulge / FLAT_MM).sqrt().ceil().clamp(4.0, 200.0) as usize
}

fn derivative(seg: PathSeg, t: f64) -> Vec2 {
    seg.to_cubic().deriv().eval(t).to_vec2()
}

/// Crossing of two pieces, as the way along each one.
fn cross(a: &Piece, b: &Piece) -> Option<(f64, f64)> {
    let (u, v) = (a.b - a.a, b.b - b.a);
    let (long_u, long_v) = (u.hypot(), v.hypot());
    let area = u.cross(v);
    if long_u < 1e-9 || long_v < 1e-9 || area.abs() < 1e-9 * long_u * long_v {
        return None;
    }
    let gap = b.a - a.a;
    let (s, t) = (gap.cross(v) / area, gap.cross(u) / area);
    let (free_s, free_t) = (TOUCH_MM / long_u, TOUCH_MM / long_v);
    let inside = (-free_s..=1.0 + free_s).contains(&s) && (-free_t..=1.0 + free_t).contains(&t);
    inside.then(|| (s.clamp(0.0, 1.0), t.clamp(0.0, 1.0)))
}

/// Moves a crossing found on straight pieces onto the two curves.
fn settle(a: &Contour, u: f64, b: &Contour, v: f64) -> (f64, f64) {
    let ((i, s0), (j, t0)) = (a.place(u), b.place(v));
    let (p, q) = (a.segs[i], b.segs[j]);
    let apart = |s: f64, t: f64| p.eval(s).distance(q.eval(t));
    let (mut s, mut t) = (s0, t0);
    for _ in 0..12 {
        let gap = q.eval(t) - p.eval(s);
        let (du, dv) = (derivative(p, s), derivative(q, t));
        let area = du.cross(dv);
        if gap.hypot() < 1e-9 || area.abs() < 1e-12 {
            break;
        }
        s = (s + gap.cross(dv) / area).clamp(0.0, 1.0);
        t = (t + gap.cross(du) / area).clamp(0.0, 1.0);
    }
    if apart(s, t) > apart(s0, t0) {
        (s, t) = (s0, t0);
    }
    (i as f64 + s, j as f64 + t)
}

/// A shape ready to be cut: its lines, and what crosses them.
pub struct Trimmer {
    contours: Vec<Contour>,
    cuts: Vec<OnceCell<Vec<f64>>>,
    others: Vec<Contour>,
}

/// Stretch that a click removes.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    contour: usize,
    /// `None` when the whole line goes.
    span: Option<(f64, f64)>,
    /// From the point asked to the line.
    pub distance: f64,
    pub path: BezPath,
}

fn to_path(segs: &[PathSeg], closed: bool) -> BezPath {
    let mut path = BezPath::new();
    if let Some(first) = segs.first() {
        path.move_to(first.start());
    }
    path.extend(segs.iter().map(PathSeg::as_path_el));
    if closed && !segs.is_empty() {
        path.close_path();
    }
    path
}

fn outlines(shape: &Shape) -> Vec<Contour> {
    shape
        .leaves()
        .iter()
        .filter(|l| !matches!(l.shape.kind, ShapeKind::Image(_)))
        .flat_map(|l| Contour::all(&l.path()))
        .collect()
}

impl Trimmer {
    /// `None` for pictures and groups, which have no line of their own.
    pub fn new(project: &Project, id: ShapeId) -> Option<Self> {
        let shape = project.shape(id)?;
        if matches!(shape.kind, ShapeKind::Image(_) | ShapeKind::Group { .. }) {
            return None;
        }
        let contours = outlines(shape);
        let area = shape.bounding_box().inflate(TOUCH_MM, TOUCH_MM);
        let visible = |s: &Shape| project.layer(s.layer).is_none_or(|l| l.visible);
        let near = |s: &Shape| {
            let b = s.bounding_box().inflate(TOUCH_MM, TOUCH_MM);
            b.x0 <= area.x1 && area.x0 <= b.x1 && b.y0 <= area.y1 && area.y0 <= b.y1
        };
        let others = project
            .shapes()
            .iter()
            .filter(|s| s.id != id && visible(s) && near(s))
            .flat_map(|s| outlines(s))
            .collect();
        Some(Self {
            cuts: contours.iter().map(|_| OnceCell::new()).collect(),
            contours,
            others,
        })
    }

    /// Positions where other lines, or itself, cross a contour.
    fn cuts(&self, index: usize) -> &[f64] {
        self.cuts[index].get_or_init(|| {
            let own = &self.contours[index];
            let pieces = own.pieces();
            let mut found = own.self_crossings(&pieces);
            let rest = self.contours.iter().enumerate();
            let rest = rest.filter(|(i, _)| *i != index).map(|(_, c)| c);
            for other in rest.chain(&self.others) {
                if let Some((a, b)) = other.ends().filter(|_| !other.closed) {
                    // Drawn up to this line, maybe not quite.
                    let near = [a, b].map(|p| own.nearest(p));
                    let near = near.into_iter().filter(|(gap, _)| *gap < SAME_MM);
                    found.extend(near.map(|(_, u)| u));
                }
                let mut theirs = other.pieces();
                theirs.sort_by(|a, b| a.bounds().x0.total_cmp(&b.bounds().x0));
                for a in &pieces {
                    let near = a.bounds();
                    let end = theirs.partition_point(|b| b.bounds().x0 <= near.x1);
                    for b in &theirs[..end] {
                        let r = b.bounds();
                        if r.x1 < near.x0 || r.y0 > near.y1 || r.y1 < near.y0 {
                            continue;
                        }
                        if let Some((s, t)) = cross(a, b) {
                            found.push(settle(own, a.position(s), other, b.position(t)).0);
                        }
                    }
                }
            }
            own.tidy(found)
        })
    }

    /// What a click at `p` would remove.
    pub fn section(&self, p: Point) -> Option<Section> {
        let (index, distance, u) = self
            .contours
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let (distance, u) = c.nearest(p);
                (i, distance, u)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let own = &self.contours[index];
        let cuts = self.cuts(index);
        let after = cuts.iter().copied().find(|c| *c > u);
        let before = cuts.iter().copied().rev().find(|c| *c <= u);
        let span = if own.closed {
            // A loop needs two crossings to lose only a part.
            let around = (cuts.first().copied(), cuts.last().copied());
            match around {
                (Some(first), Some(last)) if cuts.len() > 1 => {
                    Some((before.unwrap_or(last), after.unwrap_or(first)))
                }
                _ => None,
            }
        } else {
            let some = !cuts.is_empty();
            some.then(|| (before.unwrap_or(0.0), after.unwrap_or(own.end())))
        };
        let path = match span {
            Some((a, b)) => to_path(&own.between(a, b), false),
            None => to_path(&own.segs, own.closed),
        };
        Some(Section {
            contour: index,
            span,
            distance,
            path,
        })
    }
}

impl Contour {
    fn self_crossings(&self, pieces: &[Piece]) -> Vec<f64> {
        let mut found = Vec::new();
        let count = pieces.len();
        for (i, a) in pieces.iter().enumerate() {
            let near = a.bounds();
            for (j, b) in pieces.iter().enumerate().skip(i + 2) {
                // Neighbours touch without crossing.
                if self.closed && i == 0 && j + 1 == count {
                    continue;
                }
                let r = b.bounds();
                if r.x1 < near.x0 || r.x0 > near.x1 || r.y1 < near.y0 || r.y0 > near.y1 {
                    continue;
                }
                if let Some((s, t)) = cross(a, b) {
                    let (u, v) = settle(self, a.position(s), self, b.position(t));
                    if (u - v).abs() > 1e-6 {
                        found.extend([u, v]);
                    }
                }
            }
        }
        found
    }
}

/// Result of a cut: the new outline of the shape, and the shapes that were
/// joined to it. An empty path means that nothing is left.
pub(crate) struct Trimmed {
    pub path: BezPath,
    pub joined: Vec<ShapeId>,
}

pub(crate) fn trim(project: &Project, id: ShapeId, p: Point, join: bool) -> Option<Trimmed> {
    let trimmer = Trimmer::new(project, id)?;
    let layer = project.shape(id)?.layer;
    let section = trimmer.section(p)?;
    let mut lines = trimmer.contours;
    let cut = lines.remove(section.contour);
    let mut fresh: Vec<Contour> = Vec::new();
    let mut spots = Vec::new();
    if let Some((a, b)) = section.span {
        let spans = if cut.closed {
            vec![(b, a)]
        } else {
            vec![(0.0, a), (b, cut.end())]
        };
        spots.extend([cut.point(a), cut.point(b)]);
        for (from, to) in spans {
            fresh.extend(Contour::new(cut.between(from, to), false));
        }
    }
    let mut joined = Vec::new();
    if join {
        // Open lines alone in their shape, that could be the other half.
        let mut others: Vec<(ShapeId, Contour)> = project
            .shapes()
            .iter()
            .filter(|s| s.id != id && s.layer == layer)
            .filter(|s| matches!(s.kind, ShapeKind::Path { .. }))
            .filter_map(|s| {
                let mut own = outlines(s);
                let only = own.pop().filter(|c| own.is_empty() && !c.closed)?;
                Some((s.id, only))
            })
            .collect();
        for line in &mut fresh {
            loop {
                let own = lines.iter().enumerate();
                let own = own.filter_map(|(i, other)| Some((i, line.join(other, &spots)?)));
                if let Some((i, longer)) = { own }.next() {
                    lines.remove(i);
                    *line = longer;
                    continue;
                }
                let found = others.iter().enumerate();
                let found =
                    found.filter_map(|(i, (_, other))| Some((i, line.join(other, &spots)?)));
                let Some((i, longer)) = { found }.next() else {
                    break;
                };
                joined.push(others.remove(i).0);
                *line = longer;
            }
        }
        // The two ends of an open line may now belong together.
        let whole = match &fresh[..] {
            [a, b] => a.join(b, &spots),
            _ => None,
        };
        if let Some(whole) = whole {
            fresh = vec![whole];
        }
    }
    lines.extend(fresh);
    let mut path = BezPath::new();
    for line in &lines {
        path.extend(to_path(&line.segs, line.closed));
    }
    Some(Trimmed { path, joined })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, CommandError, CommandRegistry, LayerId, NewShape};
    use kurbo::Shape as _;
    use std::f64::consts::PI;

    struct Desk {
        project: Project,
        registry: CommandRegistry,
    }

    impl Desk {
        fn new(shapes: Vec<NewShape>) -> Self {
            let mut desk = Self {
                project: Project::default(),
                registry: CommandRegistry::default(),
            };
            desk.run(Command::AddShapes { shapes }).unwrap();
            desk
        }

        fn run(&mut self, command: Command) -> Result<(), CommandError> {
            self.registry
                .execute(&mut self.project, command)
                .map(|_| ())
        }

        fn id(&self, index: usize) -> ShapeId {
            self.project.shapes()[index].id
        }

        fn trim(&mut self, index: usize, at: (f64, f64)) {
            let id = self.id(index);
            self.run(Command::Trim {
                id,
                at: [at.0, at.1],
                join: true,
            })
            .unwrap();
        }

        fn length(&self) -> f64 {
            self.project
                .shapes()
                .iter()
                .map(|s| s.to_bezpath().perimeter(1e-6))
                .sum()
        }
    }

    fn circle(x: f64, y: f64, r: f64) -> NewShape {
        NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: r, ry: r }).at(x, y)
    }

    fn line(points: &[(f64, f64)]) -> NewShape {
        let mut path = BezPath::new();
        path.move_to(points[0]);
        points[1..].iter().for_each(|p| path.line_to(*p));
        NewShape::path(LayerId::DEFAULT, path)
    }

    #[test]
    fn two_circles_become_one_outline() {
        // Centers 10 mm apart, radius 10: each loses a third of its length.
        let mut desk = Desk::new(vec![circle(50.0, 50.0, 10.0), circle(60.0, 50.0, 10.0)]);
        desk.trim(0, (60.0, 50.0));
        assert_eq!(desk.project.shapes().len(), 2);
        assert!((desk.length() - (40.0 * PI - 20.0 * PI / 3.0)).abs() < 0.01);
        let whole = |s: &std::sync::Arc<Shape>| matches!(s.kind, ShapeKind::Ellipse { .. });
        let other = desk.project.shapes().iter().position(whole).unwrap();
        desk.trim(other, (50.0, 50.0));
        // The two arcs meet: a single closed line, still made of curves.
        assert_eq!(desk.project.shapes().len(), 1);
        assert!((desk.length() - 80.0 * PI / 3.0).abs() < 0.01);
        let union = 200.0 * PI - 2.0 * (100.0 * PI / 3.0 - 25.0 * 3.0_f64.sqrt());
        let area = desk.project.shapes()[0].region().area();
        // Flattening stays 0.01 mm inside the curves.
        assert!((area - union).abs() < 0.6, "{area} {union}");
        assert!(desk.project.shapes()[0].to_bezpath().elements().len() < 16);
        // One undo per cut, exact.
        desk.registry.undo(&mut desk.project);
        desk.registry.undo(&mut desk.project);
        assert!((desk.length() - 40.0 * PI).abs() < 0.01);
    }

    #[test]
    fn a_line_loses_the_part_between_two_others() {
        let mut desk = Desk::new(vec![
            line(&[(0.0, 10.0), (100.0, 10.0)]),
            line(&[(30.0, 0.0), (30.0, 20.0)]),
            // Ends on the line, without going through.
            line(&[(70.0, 10.0), (70.0, 40.0)]),
        ]);
        desk.trim(0, (50.0, 11.0));
        // 40 mm less. The right end now goes on with the line that met it.
        assert!((desk.length() - 110.0).abs() < 1e-6, "{}", desk.length());
        assert_eq!(desk.project.shapes().len(), 2);
        // The end of a line goes up to the crossing only.
        desk.trim(0, (5.0, 10.0));
        assert!((desk.length() - 80.0).abs() < 1e-6, "{}", desk.length());
    }

    #[test]
    fn a_line_alone_goes_entirely() {
        let mut desk = Desk::new(vec![circle(20.0, 20.0, 5.0), circle(60.0, 20.0, 5.0)]);
        desk.trim(0, (25.0, 20.0));
        assert_eq!(desk.project.shapes().len(), 1);
        // One crossing is not enough to open a loop.
        let mut desk = Desk::new(vec![
            circle(20.0, 20.0, 5.0),
            line(&[(20.0, 20.0), (40.0, 20.0)]),
        ]);
        desk.trim(0, (15.0, 20.0));
        assert_eq!(desk.project.shapes().len(), 1);
    }

    #[test]
    fn a_shape_that_crosses_itself() {
        // Four strokes of 20 or 28.3 mm, that cross once at (10, 10).
        let mut desk = Desk::new(vec![line(&[
            (0.0, 0.0),
            (20.0, 20.0),
            (20.0, 0.0),
            (0.0, 20.0),
        ])]);
        desk.trim(0, (20.0, 10.0));
        let half = 20.0 * 2.0_f64.sqrt();
        assert!((desk.length() - half).abs() < 1e-6, "{}", desk.length());
    }

    #[test]
    fn a_line_through_corners() {
        let mut desk = Desk::new(vec![
            NewShape::rect(LayerId::DEFAULT, 0.0, 0.0, 20.0, 20.0),
            line(&[(-5.0, -5.0), (25.0, 25.0)]),
        ]);
        desk.trim(0, (0.0, 10.0));
        let id = desk.id(0);
        let kept = desk.project.shape(id).unwrap().to_bezpath();
        assert!((kept.perimeter(1e-6) - 40.0).abs() < 1e-6);
    }

    #[test]
    fn holes_and_layers_stay() {
        use kurbo::Circle;
        let mut ring: BezPath = Circle::new((0.0, 0.0), 20.0).to_path(1e-4);
        ring.extend(Circle::new((0.0, 0.0), 10.0).to_path(1e-4));
        let mut desk = Desk::new(vec![
            NewShape::path(LayerId::Cut(4), ring).at(50.0, 50.0),
            line(&[(20.0, 50.0), (80.0, 50.0)]),
        ]);
        desk.trim(0, (50.0, 70.0));
        let id = desk.id(0);
        let shape = desk.project.shape(id).unwrap();
        assert_eq!(shape.layer, LayerId::Cut(4));
        let left = shape.to_bezpath().perimeter(1e-6);
        assert!((left - 40.0 * PI).abs() < 0.01, "{left}");
    }

    #[test]
    fn groups_and_bad_points_are_refused() {
        let mut desk = Desk::new(vec![circle(0.0, 0.0, 5.0), circle(5.0, 0.0, 5.0)]);
        let id = desk.id(0);
        let at = [f64::NAN, 0.0];
        assert!(desk.run(Command::Trim { id, at, join: true }).is_err());
        let ids = vec![desk.id(0), desk.id(1)];
        desk.run(Command::Group { ids }).unwrap();
        let (id, at) = (desk.id(0), [5.0, 0.0]);
        let refused = desk.run(Command::Trim { id, at, join: true });
        assert_eq!(refused, Err(CommandError::GroupedShape));
        assert_eq!(desk.project.shapes().len(), 1);
    }
}
