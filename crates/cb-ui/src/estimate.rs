//! Time, size and warnings of the job, kept up to date in the background.

use crate::jobs::Background;
use crate::state::State;
use crate::theme;
use cb_cam::{CamError, JobOptions, JobStats, Move, Warning, generate_toolpath};
use cb_core::geom::flatten;
use cb_core::kurbo::{Point, Rect};
use cb_core::{LayerId, Project, ShapeId, ShapeKind};
use cb_mcp::{JobSettings, Workspace};
use eframe::egui::{Color32, Context};
use std::time::{Duration, Instant};

/// Quiet time before a new computation, so that drawing stays smooth.
const PAUSE: Duration = Duration::from_millis(500);
/// Points of the small drawing. More would not be seen.
const MAX_POINTS: usize = 30_000;

#[derive(Clone, PartialEq)]
struct Key {
    revision: u64,
    settings: JobSettings,
    only: Option<Vec<ShapeId>>,
    /// Changes with the painted places.
    brush: u64,
}

pub struct Outline {
    pub layer: LayerId,
    pub color: Color32,
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
}

pub struct Estimate {
    pub stats: JobStats,
    /// Everything done at working speed, on the bed.
    pub area: Rect,
    /// Everything burnt.
    pub burnt: Rect,
    /// Box that goes under the head.
    pub placed: Rect,
    /// What a touch-up burns again.
    pub burnt_lines: Vec<[Point; 2]>,
    pub warnings: Vec<Warning>,
}

pub struct Summary {
    pub job: Result<Estimate, CamError>,
    pub outlines: Vec<Outline>,
}

#[derive(Default)]
pub struct Estimates {
    task: Background<(Key, Summary)>,
    /// Last request seen, and when it changed.
    wanted: Option<(Key, Instant)>,
    /// The last result is for an older drawing or older settings.
    late: bool,
    last: Option<(Key, Summary)>,
}

impl Estimates {
    /// Last result, maybe a little late.
    pub fn summary(&self) -> Option<&Summary> {
        self.last.as_ref().map(|(_, s)| s)
    }

    pub fn is_late(&self) -> bool {
        self.late
    }
}

fn outlines(project: &Project) -> Vec<Outline> {
    let bed = project.bed.rect();
    let tolerance = bed.width().max(bed.height()) / 1500.0;
    let mut left = MAX_POINTS;
    let mut out = Vec::new();
    for leaf in project.shapes().iter().flat_map(|s| s.leaves()) {
        let layer = leaf.shape.layer;
        let color = project
            .layer(layer)
            .map_or(theme::MUTED, |l| theme::rgb(l.color));
        for line in flatten(&leaf.path(), tolerance) {
            if line.points.len() > left {
                return out;
            }
            left -= line.points.len();
            out.push(Outline {
                layer,
                color,
                closed: line.closed || matches!(leaf.shape.kind, ShapeKind::Image(_)),
                points: line.points.iter().map(|p| [p.x, p.y]).collect(),
            });
        }
    }
    out
}

fn compute(project: &Project, options: &JobOptions) -> Summary {
    let job = generate_toolpath(project, options).and_then(|toolpath| {
        let area = toolpath.work_bounds().ok_or(CamError::NothingToBurn)?;
        let burnt = toolpath.burn_bounds().unwrap_or(area);
        let retouched = toolpath.moves().filter(|_| options.touch_up.is_some());
        let burnt_lines = retouched
            .filter(|m| m.is_burning() && matches!(m, Move::Cut(_)))
            .map(|m| m.ends().into())
            .take(MAX_POINTS)
            .collect();
        Ok(Estimate {
            stats: JobStats::compute(&toolpath, options),
            area,
            burnt,
            placed: toolpath.placed_bounds().unwrap_or(burnt),
            burnt_lines,
            warnings: toolpath.warnings,
        })
    });
    Summary {
        job,
        outlines: outlines(project),
    }
}

/// Starts again when something changed. Called while a step shows the result.
pub fn refresh(ctx: &Context, state: &mut State, w: &Workspace) {
    if let Some(result) = state.estimates.task.poll() {
        state.estimates.last = Some(result);
    }
    let options = state.job.options(w, &state.selection);
    let key = Key {
        revision: w.registry.revision(),
        settings: w.settings.clone(),
        only: options.only.clone(),
        brush: state.job.brush.revision,
    };
    let known = state
        .estimates
        .last
        .as_ref()
        .is_some_and(|(k, _)| *k == key);
    state.estimates.late = !known;
    // A value being dragged changes at every frame: wait for its end.
    if known || state.estimates.task.is_busy() || ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let fresh = state.estimates.last.is_none();
    let wanted = &mut state.estimates.wanted;
    if wanted.as_ref().is_none_or(|(k, _)| *k != key) {
        *wanted = Some((key.clone(), Instant::now()));
    }
    let left = wanted
        .as_ref()
        .map_or(PAUSE, |(_, since)| PAUSE.saturating_sub(since.elapsed()));
    if !left.is_zero() && !fresh {
        return ctx.request_repaint_after(left);
    }
    let project = w.project.clone();
    state
        .estimates
        .task
        .start(ctx, move || (key, compute(&project, &options)));
}
