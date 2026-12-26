//! Looks for what usually spoils a job, before it starts.

use crate::options::{JobOptions, LayerOrder, StartMode};
use crate::toolpath::Toolpath;
use cb_core::geom::{FillRule, Join, Polyline, Region, RegionOp, flatten};
use cb_core::kurbo::{Affine, BezPath, PathEl, Point, Rect};
use cb_core::{Command, CutLayer, CutMode, LayerId, Project, ShapeId, ShapeKind};
use std::collections::BTreeSet;

/// Two outlines closer than this are the same one.
const SAME_MM: f64 = 0.05;
/// Ends closer than this were meant to touch.
const NEARLY_MM: f64 = 1.0;
/// Wood narrower than this breaks or burns away.
pub const THIN_MM: f64 = 1.0;
/// Larger drawings are not searched for thin parts, to keep the wait short.
const MAX_THIN_POINTS: usize = 150_000;
const MAX_NESTED: usize = 1500;
const MAX_PASSES: f64 = 20.0;

/// What is known of the laser and of the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Need {
    pub watts: f64,
    /// Energy that goes through the sheet, in joules for each millimetre.
    pub cut_j_per_mm: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IssueKind {
    /// Outlines drawn twice at the same place.
    Duplicates(usize),
    /// Outlines whose two ends almost touch.
    NearlyClosed(usize),
    /// Lines that a fill cannot use.
    OpenInFill(LayerId),
    ThinParts(usize),
    /// Passes set, and passes that the material needs.
    WeakCut {
        layer: LayerId,
        passes: u32,
        needed: u32,
    },
    /// Something is engraved after a cut, on parts that may have moved.
    CutsFirst,
    /// Holes are cut after the outline around them.
    HolesLast,
    OutsideBed,
    /// Faster than the machine goes.
    TooFast(LayerId),
    /// Hidden on screen, but burnt.
    Hidden(LayerId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fix {
    Command(Command),
    EngraveFirst,
    HolesFirst,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub kind: IssueKind,
    /// Where to look.
    pub place: Option<Rect>,
    pub fix: Option<Fix>,
}

impl IssueKind {
    /// True for what the user may have done on purpose.
    pub fn may_be_wanted(&self) -> bool {
        matches!(
            self,
            Self::WeakCut { .. } | Self::ThinParts(_) | Self::Hidden(_)
        )
    }
}

/// One outline of the drawing.
struct Outline<'a> {
    /// Shape of the page it belongs to.
    shape: usize,
    /// Place among the outlines of a plain path, in the order of its data.
    index: usize,
    layer: &'a CutLayer,
    line: Polyline,
    bounds: Rect,
    text: bool,
}

/// Splits a path where the pen is lifted.
fn subpaths(path: &BezPath) -> Vec<BezPath> {
    let mut out: Vec<BezPath> = Vec::new();
    for el in path.elements() {
        match out.last_mut() {
            Some(last) if !matches!(el, PathEl::MoveTo(_)) => last.push(*el),
            _ => out.push(BezPath::from_vec(vec![*el])),
        }
    }
    out
}

fn join(list: impl IntoIterator<Item = BezPath>) -> BezPath {
    let mut path = BezPath::new();
    for part in list {
        path.extend(part.elements().iter().copied());
    }
    path
}

fn outlines<'a>(project: &'a Project, options: &JobOptions) -> Vec<Outline<'a>> {
    let mut out = Vec::new();
    for (shape, s) in project.shapes().iter().enumerate() {
        if options
            .only
            .as_ref()
            .is_some_and(|ids| !ids.contains(&s.id))
        {
            continue;
        }
        let mut index = 0;
        for leaf in s.leaves() {
            let layer = project.layer(leaf.shape.layer).filter(|l| l.is_burned());
            let picture = matches!(leaf.shape.kind, ShapeKind::Image(_));
            let Some(layer) = layer.filter(|_| !picture) else {
                continue;
            };
            for part in subpaths(&leaf.path()) {
                // A dot has no outline, but still counts as a part.
                for line in flatten(&part, options.tolerance_mm) {
                    out.push(Outline {
                        shape,
                        index,
                        layer,
                        bounds: cb_core::kurbo::Shape::bounding_box(&part),
                        line,
                        text: matches!(leaf.shape.kind, ShapeKind::Text(_)),
                    });
                }
                index += 1;
            }
        }
    }
    out
}

fn around(bounds: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    bounds.into_iter().reduce(|a, b| a.union(b))
}

fn same(a: &Outline<'_>, b: &Outline<'_>) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= SAME_MM;
    let length = a.line.length();
    a.layer.id == b.layer.id
        && a.line.closed == b.line.closed
        && near(a.bounds.x0, b.bounds.x0)
        && near(a.bounds.y0, b.bounds.y0)
        && near(a.bounds.x1, b.bounds.x1)
        && near(a.bounds.y1, b.bounds.y1)
        && (length - b.line.length()).abs() <= SAME_MM.max(length * 1e-3)
        && follows(&a.line, &b.line)
        && follows(&b.line, &a.line)
}

/// True when points spread along `a` all lie on `b`.
fn follows(a: &Polyline, b: &Polyline) -> bool {
    let step = a.points.len().div_ceil(24).max(1);
    a.points
        .iter()
        .step_by(step)
        .all(|p| b.nearest(*p).is_some_and(|(d, _)| d <= SAME_MM))
}

/// Outlines that repeat an earlier one.
fn repeated(list: &[Outline<'_>]) -> Vec<bool> {
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|a, b| list[*a].bounds.x0.total_cmp(&list[*b].bounds.x0));
    let mut out = vec![false; list.len()];
    for (i, a) in order.iter().enumerate() {
        let near = order[i + 1..]
            .iter()
            .take_while(|b| list[**b].bounds.x0 <= list[*a].bounds.x0 + SAME_MM);
        for b in near {
            if same(&list[*a], &list[*b]) {
                out[*a.max(b)] = true;
            }
        }
    }
    out
}

fn duplicates(project: &Project, list: &[Outline<'_>], again: &[bool]) -> Option<Issue> {
    let count = again.iter().filter(|a| **a).count();
    if count == 0 {
        return None;
    }
    let shapes: BTreeSet<usize> = list
        .iter()
        .zip(again)
        .filter(|(_, a)| **a)
        .map(|(o, _)| o.shape)
        .collect();
    let (mut delete, mut commands): (Vec<ShapeId>, Vec<Command>) = (Vec::new(), Vec::new());
    for index in shapes {
        let Some(shape) = project.shapes().get(index) else {
            continue;
        };
        let own: Vec<(&Outline<'_>, bool)> = list
            .iter()
            .zip(again.iter().copied())
            .filter(|(o, _)| o.shape == index)
            .collect();
        let burnt = |s: &cb_core::shape::Leaf<'_>| {
            project
                .layer(s.shape.layer)
                .is_some_and(CutLayer::is_burned)
                && !matches!(s.shape.kind, ShapeKind::Image(_))
        };
        if own.iter().all(|(_, again)| *again) && shape.leaves().iter().all(burnt) {
            delete.push(shape.id);
        } else if let ShapeKind::Path { path } = &shape.kind {
            let kept = subpaths(path)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !own.iter().any(|(o, again)| *again && o.index == *i))
                .map(|(_, p)| p);
            commands.push(Command::SetShapeKind {
                id: shape.id,
                kind: ShapeKind::Path { path: join(kept) },
            });
        }
    }
    if !delete.is_empty() {
        commands.push(Command::DeleteShapes { ids: delete });
    }
    let bounds = list.iter().zip(again).filter(|(_, a)| **a);
    Some(Issue {
        kind: IssueKind::Duplicates(count),
        place: around(bounds.map(|(o, _)| o.bounds)),
        fix: (!commands.is_empty()).then_some(Fix::Command(Command::Batch { commands })),
    })
}

fn gap(line: &Polyline) -> Option<f64> {
    let (a, b) = (line.points.first()?, line.points.last()?);
    let gap = a.distance(*b);
    let open = !line.closed && line.points.len() > 2;
    (open && gap <= NEARLY_MM && line.length() > gap * 10.0).then_some(gap)
}

fn nearly_closed(project: &Project, list: &[Outline<'_>]) -> Option<Issue> {
    let found: Vec<&Outline<'_>> = list.iter().filter(|o| gap(&o.line).is_some()).collect();
    if found.is_empty() {
        return None;
    }
    let shapes: BTreeSet<usize> = found.iter().map(|o| o.shape).collect();
    let mut commands = Vec::new();
    for index in shapes {
        let Some(shape) = project.shapes().get(index) else {
            continue;
        };
        let ShapeKind::Path { path } = &shape.kind else {
            continue;
        };
        let parts = subpaths(path).into_iter().enumerate().map(|(i, mut part)| {
            if found.iter().any(|o| o.shape == index && o.index == i) {
                part.close_path();
            }
            part
        });
        commands.push(Command::SetShapeKind {
            id: shape.id,
            kind: ShapeKind::Path { path: join(parts) },
        });
    }
    Some(Issue {
        kind: IssueKind::NearlyClosed(found.len()),
        place: around(found.iter().map(|o| o.bounds)),
        fix: (!commands.is_empty()).then_some(Fix::Command(Command::Batch { commands })),
    })
}

fn open_in_fill(list: &[Outline<'_>]) -> Vec<Issue> {
    let open = |o: &&Outline<'_>| {
        o.layer.mode != CutMode::Line && !o.line.closed && gap(&o.line).is_none()
    };
    let layers: BTreeSet<LayerId> = list.iter().filter(open).map(|o| o.layer.id).collect();
    layers
        .into_iter()
        .map(|id| Issue {
            kind: IssueKind::OpenInFill(id),
            place: around(
                list.iter()
                    .filter(open)
                    .filter(|o| o.layer.id == id)
                    .map(|o| o.bounds),
            ),
            fix: None,
        })
        .collect()
}

/// Energy left on each millimetre of line.
pub fn energy_j_per_mm(layer: &CutLayer, watts: f64) -> f64 {
    let speed = (layer.speed_mm_per_min / 60.0).max(1e-9);
    watts * layer.max_power_pct / 100.0 * f64::from(layer.passes) / speed
}

/// Lines that only mark the surface: too weak to be a cut that went wrong.
fn only_marks(layer: &CutLayer, need: &Need) -> bool {
    need.cut_j_per_mm
        .is_some_and(|j| energy_j_per_mm(layer, need.watts) < j * 0.35)
}

fn weak_cuts(project: &Project, list: &[Outline<'_>], need: &Need) -> Vec<Issue> {
    let Some(energy) = need.cut_j_per_mm.filter(|j| *j > 0.0) else {
        return Vec::new();
    };
    let own = |id: LayerId| list.iter().filter(move |o| o.layer.id == id);
    project
        .layers
        .iter()
        .filter(|l| l.mode == CutMode::Line && !l.perforated)
        // Letters followed by a thin line are engraved, not cut.
        .filter(|l| own(l.id).any(|o| !o.text))
        .filter_map(|l| {
            let part = energy_j_per_mm(l, need.watts) / energy;
            if !(part.is_finite() && part > 0.0 && part < 0.7) {
                return None;
            }
            let needed = (f64::from(l.passes) / part).ceil();
            let fix = (needed <= MAX_PASSES).then(|| {
                let layer = CutLayer {
                    passes: needed as u32,
                    ..l.clone()
                };
                Fix::Command(Command::UpdateLayer { layer })
            });
            Some(Issue {
                kind: IssueKind::WeakCut {
                    layer: l.id,
                    passes: l.passes,
                    needed: needed.min(1000.0) as u32,
                },
                place: around(own(l.id).map(|o| o.bounds)),
                fix,
            })
        })
        .collect()
}

/// Parts of the cut pieces that a disc of [`THIN_MM`] cannot enter.
fn thin_parts(list: &[Outline<'_>], again: &[bool], need: &Need) -> Option<Issue> {
    let lines: Vec<Polyline> = list
        .iter()
        .zip(again)
        .filter(|(o, again)| {
            !**again && o.line.closed && o.layer.mode == CutMode::Line && !only_marks(o.layer, need)
        })
        .map(|(o, _)| o.line.clone())
        .collect();
    let points: usize = lines.iter().map(|l| l.points.len()).sum();
    if lines.is_empty() || points > MAX_THIN_POINTS {
        return None;
    }
    let region = Region::from_polylines(&lines, FillRule::EvenOdd);
    let half = THIN_MM / 2.0;
    // A little more on the way back, so that rounding leaves no slivers.
    let wide = region
        .offset(-half, Join::Round)
        .offset(half + 0.03, Join::Round);
    let rest = region.combine(&wide, RegionOp::Difference);
    // The tip of a corner is always thin: only longer strips count.
    let found: Vec<Rect> = rest
        .contours()
        .filter(|c| c.signed_area().abs() > 1.5 * THIN_MM * THIN_MM)
        .map(|c| {
            let start = c.points.first().copied().unwrap_or_default();
            c.points
                .iter()
                .fold(Rect::from_points(start, start), |r, p| r.union_pt(*p))
        })
        .collect();
    (!found.is_empty()).then(|| Issue {
        kind: IssueKind::ThinParts(found.len()),
        place: around(found.iter().copied()),
        fix: None,
    })
}

fn order(
    project: &Project,
    options: &JobOptions,
    toolpath: &Toolpath,
    list: &[Outline<'_>],
) -> Vec<Issue> {
    let mut out = Vec::new();
    let is_cut = |id: LayerId| project.layer(id).is_some_and(|l| l.mode == CutMode::Line);
    let first = toolpath.blocks.iter().position(|b| is_cut(b.layer));
    let late = first.is_some_and(|i| toolpath.blocks[i..].iter().any(|b| !is_cut(b.layer)));
    if late && options.order == LayerOrder::ByNumber {
        out.push(Issue {
            kind: IssueKind::CutsFirst,
            place: None,
            fix: Some(Fix::EngraveFirst),
        });
    }
    let cuts: Vec<&Outline<'_>> = list
        .iter()
        .filter(|o| o.layer.mode == CutMode::Line && o.line.closed)
        .collect();
    let nested = || {
        cuts.iter().any(|a| {
            cuts.iter().any(|b| {
                a.layer.id == b.layer.id
                    && a.bounds.area() < b.bounds.area()
                    && b.bounds.contains_rect(a.bounds)
                    && a.line.points.first().is_some_and(|p| b.line.contains(*p))
            })
        })
    };
    if !options.inner_first && cuts.len() <= MAX_NESTED && nested() {
        out.push(Issue {
            kind: IssueKind::HolesLast,
            place: None,
            fix: Some(Fix::HolesFirst),
        });
    }
    out
}

fn outside(project: &Project, options: &JobOptions, toolpath: &Toolpath) -> Option<Issue> {
    if options.start != StartMode::Absolute {
        return None;
    }
    let work = toolpath.work_bounds()?;
    let bed = options.bed.rect();
    let shift = |low: f64, high: f64, from: f64, to: f64| {
        if low < from - 1e-3 {
            from - low
        } else if high > to + 1e-3 {
            to - high
        } else {
            0.0
        }
    };
    let dx = shift(work.x0, work.x1, bed.x0, bed.x1);
    let dy = shift(work.y0, work.y1, bed.y0, bed.y1);
    if dx == 0.0 && dy == 0.0 {
        return None;
    }
    let fits = work.width() <= bed.width() && work.height() <= bed.height();
    let ids: Vec<ShapeId> = project.shapes().iter().map(|s| s.id).collect();
    Some(Issue {
        kind: IssueKind::OutsideBed,
        place: Some(work),
        fix: fits.then(|| Fix::Command(Command::transform(ids, Affine::translate((dx, dy))))),
    })
}

fn layers(project: &Project, options: &JobOptions) -> Vec<Issue> {
    let mut out = Vec::new();
    for layer in project.layers.iter().filter(|l| l.is_burned()) {
        let place = around(
            project
                .shapes()
                .iter()
                .filter(|s| options.only.as_ref().is_none_or(|ids| ids.contains(&s.id)))
                .filter(|s| s.leaves().iter().any(|l| l.shape.layer == layer.id))
                .map(|s| s.bounding_box()),
        );
        if place.is_none() {
            continue;
        }
        let change = |layer| Some(Fix::Command(Command::UpdateLayer { layer }));
        let max = options.rapid_speed_mm_min;
        if layer.speed_mm_per_min > max * 1.001 {
            out.push(Issue {
                kind: IssueKind::TooFast(layer.id),
                place,
                fix: change(CutLayer {
                    speed_mm_per_min: max,
                    ..layer.clone()
                }),
            });
        }
        if !layer.visible {
            out.push(Issue {
                kind: IssueKind::Hidden(layer.id),
                place,
                fix: change(CutLayer {
                    visible: true,
                    ..layer.clone()
                }),
            });
        }
    }
    out
}

/// Everything worth a look, the most serious first.
pub fn check(
    project: &Project,
    options: &JobOptions,
    toolpath: &Toolpath,
    need: &Need,
) -> Vec<Issue> {
    if options.touch_up.is_some() {
        // The rest of the drawing is already burnt.
        return Vec::new();
    }
    let list = outlines(project, options);
    let again = repeated(&list);
    let mut out: Vec<Issue> = outside(project, options, toolpath).into_iter().collect();
    out.extend(duplicates(project, &list, &again));
    out.extend(nearly_closed(project, &list));
    out.extend(open_in_fill(&list));
    out.extend(order(project, options, toolpath, &list));
    out.extend(weak_cuts(project, &list, need));
    out.extend(thin_parts(&list, &again, need));
    out.extend(layers(project, options));
    out
}

/// Middle of a place, to look at it.
impl Issue {
    pub fn center(&self) -> Option<Point> {
        self.place.map(|r| r.center())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate_toolpath;
    use cb_core::{CommandRegistry, NewShape};

    const NEED: Need = Need {
        watts: 5.0,
        cut_j_per_mm: Some(3.0),
    };

    struct Bench {
        project: Project,
        registry: CommandRegistry,
        options: JobOptions,
    }

    impl Bench {
        fn new() -> Self {
            let project = Project::default();
            let options = JobOptions::new(project.bed.clone());
            let mut bench = Self {
                project,
                registry: CommandRegistry::default(),
                options,
            };
            // 5 W, 6 mm/s, 4 passes: 3.3 J/mm.
            bench.layer(0, |l| {
                (l.speed_mm_per_min, l.max_power_pct, l.passes) = (360.0, 100.0, 4);
            });
            bench
        }

        fn run(&mut self, command: Command) -> Vec<ShapeId> {
            let done = self.registry.execute(&mut self.project, command);
            done.unwrap().created
        }

        fn layer(&mut self, index: u8, change: impl FnOnce(&mut CutLayer)) {
            let mut layer = self.project.layer(LayerId::Cut(index)).unwrap().clone();
            change(&mut layer);
            self.run(Command::UpdateLayer { layer });
        }

        fn rect(&mut self, layer: u8, x: f64, y: f64, w: f64, h: f64) {
            let shape = NewShape::rect(LayerId::Cut(layer), x, y, w, h);
            self.run(Command::add(shape));
        }

        fn path(&mut self, d: &str) {
            let path = BezPath::from_svg(d).unwrap();
            self.run(Command::add(NewShape::path(LayerId::DEFAULT, path)));
        }

        fn issues(&self) -> Vec<Issue> {
            let toolpath = generate_toolpath(&self.project, &self.options).unwrap();
            check(&self.project, &self.options, &toolpath, &NEED)
        }

        fn kinds(&self) -> Vec<IssueKind> {
            self.issues().iter().map(|i| i.kind).collect()
        }

        /// Fixes the only problem, and checks that nothing is left.
        fn fix(&mut self) {
            let issues = self.issues();
            assert_eq!(issues.len(), 1, "{issues:?}");
            match issues[0].fix.clone().unwrap() {
                Fix::Command(command) => {
                    self.run(command);
                }
                Fix::EngraveFirst => self.options.order = LayerOrder::EngraveFirst,
                Fix::HolesFirst => self.options.inner_first = true,
            }
            assert_eq!(self.kinds(), []);
        }
    }

    #[test]
    fn a_good_drawing_has_no_problem() {
        let mut b = Bench::new();
        b.rect(0, 10.0, 10.0, 80.0, 50.0);
        b.rect(0, 20.0, 20.0, 10.0, 10.0);
        // Neighbours that share a side are not duplicates.
        b.rect(0, 90.0, 10.0, 80.0, 50.0);
        let star = ShapeKind::Polygon {
            sides: 5,
            radius: 20.0,
            star_ratio: Some(0.4),
        };
        b.run(Command::add(
            NewShape::new(LayerId::DEFAULT, star).at(50.0, 120.0),
        ));
        b.run(Command::add(
            NewShape::new(LayerId::DEFAULT, ShapeKind::Ellipse { rx: 30.0, ry: 9.0 })
                .at(130.0, 120.0),
        ));
        assert_eq!(b.kinds(), []);
    }

    #[test]
    fn copies_on_top_of_each_other_go_away() {
        let mut b = Bench::new();
        for _ in 0..3 {
            b.rect(0, 10.0, 10.0, 80.0, 50.0);
        }
        // The same square drawn the other way around, inside one path.
        b.path("M100 100 h20 v20 h-20 z M120 120 v-20 h-20 v20 z M150 100 h9 v9 h-9 z");
        assert_eq!(b.kinds(), [IssueKind::Duplicates(3)]);
        b.fix();
        assert_eq!(b.project.shapes().len(), 2);
        let ShapeKind::Path { path } = &b.project.shapes()[1].kind else {
            panic!("the path is still a path");
        };
        assert_eq!(subpaths(path).len(), 2);
    }

    #[test]
    fn a_small_gap_is_closed() {
        let mut b = Bench::new();
        b.path("M10 10 h50 v50 h-50 v-49.6 M100 10 h40 v40");
        assert_eq!(b.kinds(), [IssueKind::NearlyClosed(1)]);
        b.fix();
    }

    #[test]
    fn a_weak_cut_gets_more_passes() {
        let mut b = Bench::new();
        b.rect(0, 10.0, 10.0, 80.0, 50.0);
        b.layer(0, |l| l.passes = 2);
        let kind = IssueKind::WeakCut {
            layer: LayerId::DEFAULT,
            passes: 2,
            needed: 4,
        };
        assert_eq!(b.kinds(), [kind]);
        b.fix();
    }

    #[test]
    fn thin_walls_are_found() {
        let mut b = Bench::new();
        b.rect(0, 10.0, 10.0, 80.0, 50.0);
        b.rect(0, 10.6, 20.0, 20.0, 20.0);
        let issues = b.issues();
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].kind, IssueKind::ThinParts(1));
        let place = issues[0].place.unwrap();
        assert!(place.x1 < 11.0 && place.height() > 18.0, "{place:?}");
    }

    #[test]
    fn order_place_speed_and_hidden_layers() {
        let mut b = Bench::new();
        b.rect(0, 10.0, 10.0, 80.0, 50.0);
        b.rect(0, 20.0, 20.0, 10.0, 10.0);
        b.options.inner_first = false;
        assert_eq!(b.kinds(), [IssueKind::HolesLast]);
        b.fix();
        b.layer(1, |l| l.mode = CutMode::Fill);
        b.rect(1, 40.0, 20.0, 10.0, 10.0);
        b.options.order = LayerOrder::ByNumber;
        assert_eq!(b.kinds(), [IssueKind::CutsFirst]);
        b.fix();
        b.layer(1, |l| l.speed_mm_per_min = 90_000.0);
        assert_eq!(b.kinds(), [IssueKind::TooFast(LayerId::Cut(1))]);
        b.fix();
        b.layer(1, |l| l.visible = false);
        assert_eq!(b.kinds(), [IssueKind::Hidden(LayerId::Cut(1))]);
        b.fix();
        let ids = b.project.shapes().iter().map(|s| s.id).collect();
        b.run(Command::translate(ids, -15.0, 0.0));
        assert_eq!(b.kinds(), [IssueKind::OutsideBed]);
        b.fix();
    }
}
