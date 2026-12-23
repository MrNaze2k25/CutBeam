//! Distances and time estimate.

use crate::options::JobOptions;
use crate::toolpath::{Move, Toolpath};
use cb_core::LayerId;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct JobStats {
    /// Travel with the laser off, run-ups included.
    pub rapid_distance_mm: f64,
    pub cut_distance_mm: f64,
    pub total_segments: usize,
    pub estimated_duration_sec: f64,
    pub layers: Vec<LayerStats>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LayerStats {
    pub layer: LayerId,
    pub cut_distance_mm: f64,
    pub duration_sec: f64,
}

/// Time at which each move ends, for the statistics and the preview.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    ends: Vec<f64>,
}

impl Timeline {
    /// Speeds up and slows down once per straight run, like the planner of a
    /// controller does.
    pub fn new(toolpath: &Toolpath, options: &JobOptions) -> Self {
        let moves: Vec<&Move> = toolpath.moves().collect();
        let mut ends = Vec::with_capacity(moves.len());
        let mut clock = 0.0;
        let mut start = 0;
        while start < moves.len() {
            let speed = speed_mm_s(moves[start], options);
            let mut end = start + 1;
            while end < moves.len()
                && speed_mm_s(moves[end], options) == speed
                && goes_on(moves[end - 1], moves[end])
            {
                end += 1;
            }
            let run = &moves[start..end];
            let waits: f64 = run.iter().map(|m| wait(m)).sum();
            let distance: f64 = run.iter().map(|m| m.length()).sum();
            let duration = trapezoid(distance, speed, options.acceleration_mm_s2) + waits;
            let begin = clock;
            let mut walked = 0.0;
            for m in run {
                walked += m.length();
                let part = if distance > 0.0 {
                    walked / distance
                } else {
                    1.0
                };
                clock = begin + duration * part;
                ends.push(clock);
            }
            start = end;
        }
        Self { ends }
    }

    pub fn duration(&self) -> f64 {
        self.ends.last().copied().unwrap_or(0.0)
    }

    /// Index of the move in progress at `time`, and how much of it is done.
    pub fn at(&self, time: f64) -> Option<(usize, f64)> {
        if self.ends.is_empty() {
            return None;
        }
        let index = self
            .ends
            .partition_point(|end| *end < time)
            .min(self.ends.len() - 1);
        let start = if index == 0 {
            0.0
        } else {
            self.ends[index - 1]
        };
        let length = self.ends[index] - start;
        let part = if length > 0.0 {
            ((time - start) / length).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Some((index, part))
    }
}

fn speed_mm_s(m: &Move, options: &JobOptions) -> f64 {
    match m {
        Move::Rapid(_) => options.rapid_speed_mm_min / 60.0,
        Move::Cut(c) => f64::from(c.speed_mm_min) / 60.0,
        Move::Dwell(d) => f64::from(d.speed_mm_min) / 60.0,
    }
}

fn wait(m: &Move) -> f64 {
    match m {
        Move::Dwell(d) => f64::from(d.seconds),
        _ => 0.0,
    }
}

/// True when the head does not need to slow down between two moves.
fn goes_on(a: &Move, b: &Move) -> bool {
    let (a, b) = (a.ends(), b.ends());
    let (u, v) = (a.1 - a.0, b.1 - b.0);
    u.dot(v) > 0.9 * u.hypot() * v.hypot()
}

fn trapezoid(distance: f64, speed: f64, acceleration: f64) -> f64 {
    let ramp = speed * speed / acceleration;
    if distance >= ramp {
        distance / speed + speed / acceleration
    } else {
        2.0 * (distance / acceleration).sqrt()
    }
}

impl JobStats {
    pub fn new(toolpath: &Toolpath, timeline: &Timeline) -> Self {
        let mut stats = Self {
            total_segments: toolpath.move_count(),
            estimated_duration_sec: timeline.duration(),
            ..Self::default()
        };
        let mut index = 0;
        let mut clock = 0.0;
        for block in &toolpath.blocks {
            let mut cut = 0.0;
            for m in &block.moves {
                if m.is_burning() {
                    cut += m.length();
                } else {
                    stats.rapid_distance_mm += m.length();
                }
            }
            stats.cut_distance_mm += cut;
            index += block.moves.len();
            let end = timeline.ends.get(index.wrapping_sub(1)).copied();
            let end = end.unwrap_or(clock);
            let duration = end - clock;
            clock = end;
            match stats.layers.iter_mut().find(|l| l.layer == block.layer) {
                Some(layer) => {
                    layer.cut_distance_mm += cut;
                    layer.duration_sec += duration;
                }
                None => stats.layers.push(LayerStats {
                    layer: block.layer,
                    cut_distance_mm: cut,
                    duration_sec: duration,
                }),
            }
        }
        stats
    }

    pub fn compute(toolpath: &Toolpath, options: &JobOptions) -> Self {
        Self::new(toolpath, &Timeline::new(toolpath, options))
    }
}
