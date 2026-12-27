//! Toolpaths computed in the background, so that large pictures do not freeze
//! the window.

use crate::retouch::Brush;
use cb_cam::{
    CamError, Issue, JobOptions, JobStats, Need, Timeline, Toolpath, check, generate_toolpath,
    to_gcode,
};
use cb_core::{CutMode, LayerId, ShapeId};
use cb_mcp::Workspace;
use eframe::egui::Context;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

pub struct Job {
    pub toolpath: Toolpath,
    pub timeline: Timeline,
    pub stats: JobStats,
    pub options: JobOptions,
    pub gcode: String,
    /// Distance between the sweeps of each layer, or `None` for outlines.
    pub intervals: HashMap<LayerId, f64>,
    /// What deserves a look before starting.
    pub issues: Vec<Issue>,
    /// Name in the history, when it is not the one of the project.
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Preview,
    Start,
    Export,
}

type Answer = Result<Job, CamError>;

/// At most one computation at a time. A new one replaces the previous.
#[derive(Default)]
pub struct JobTask {
    waiting: Option<(Purpose, Receiver<Answer>)>,
    /// Burn only the selected shapes.
    pub selection_only: bool,
    /// Burn only what was painted.
    pub brush: Brush,
    /// G-code waiting for a file name.
    pub export: Option<String>,
}

impl Job {
    fn compute(project: &cb_core::Project, options: JobOptions, need: Option<Need>) -> Answer {
        let toolpath = generate_toolpath(project, &options)?;
        let issues = need.map_or_else(Vec::new, |need| check(project, &options, &toolpath, &need));
        let gcode = to_gcode(&toolpath, &options)?;
        let timeline = Timeline::new(&toolpath, &options);
        let stats = JobStats::new(&toolpath, &timeline);
        Ok(Self {
            toolpath,
            timeline,
            stats,
            options,
            gcode,
            intervals: project
                .layers
                .iter()
                .filter(|l| l.mode != CutMode::Line)
                .map(|l| (l.id, l.interval_mm))
                .collect(),
            issues,
            title: None,
        })
    }
}

impl JobTask {
    /// Settings of the next job, limited to what the user chose.
    pub fn options(&self, w: &Workspace, selection: &[ShapeId]) -> JobOptions {
        let only = (self.selection_only && !selection.is_empty()).then(|| selection.to_vec());
        JobOptions {
            touch_up: self.brush.touch_up(),
            ..w.job_options(only)
        }
    }

    /// With `need`, also looks for problems.
    pub fn start(
        &mut self,
        w: &Workspace,
        selection: &[ShapeId],
        purpose: Purpose,
        need: Option<Need>,
    ) {
        let options = self.options(w, selection);
        let project = w.project.clone();
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            // Nobody listens any more when a newer job replaced this one.
            let _ = sender.send(Job::compute(&project, options, need));
        });
        self.waiting = Some((purpose, receiver));
    }

    pub fn is_busy(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn poll(&mut self) -> Option<(Purpose, Answer)> {
        let (purpose, receiver) = self.waiting.as_ref()?;
        let purpose = *purpose;
        match receiver.try_recv() {
            Ok(answer) => {
                self.waiting = None;
                Some((purpose, answer))
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.waiting = None;
                None
            }
        }
    }
}

/// Work of one window, done without freezing it.
pub struct Background<T>(Option<Receiver<T>>);

impl<T> Default for Background<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Send + 'static> Background<T> {
    pub fn start(&mut self, ctx: &Context, work: impl FnOnce() -> T + Send + 'static) {
        let (sender, receiver) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // The window may be gone by then.
            let _ = sender.send(work());
            ctx.request_repaint();
        });
        self.0 = Some(receiver);
    }

    pub fn is_busy(&self) -> bool {
        self.0.is_some()
    }

    pub fn poll(&mut self) -> Option<T> {
        let result = match self.0.as_ref()?.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        self.0 = None;
        result
    }
}

/// `1:02:03` or `2:03`.
pub fn duration_text(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_readable() {
        assert_eq!(duration_text(0.4), "0:00");
        assert_eq!(duration_text(123.0), "2:03");
        assert_eq!(duration_text(3723.0), "1:02:03");
        assert_eq!(duration_text(f64::NAN), "0:00");
    }
}
