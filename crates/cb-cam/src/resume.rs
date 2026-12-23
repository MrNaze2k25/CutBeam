//! Going on with a job that was interrupted.
//!
//! A program can only start in its middle after giving back to the machine
//! everything the skipped lines had set: position, speed, power, laser mode,
//! air and zero.

use cb_core::kurbo::{Point, Rect};

/// Lines a controller may have accepted without doing them yet.
const LOOK_BACK: usize = 200;
/// A head farther than this from the drawing says nothing about the progress.
const NEAR_MM: f64 = 3.0;

/// A program written by [`crate::to_gcode`], without its comments.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    lines: Vec<String>,
}

/// What the lines read so far have set.
#[derive(Debug, Clone, PartialEq, Default)]
struct Modal {
    x: Option<f64>,
    y: Option<f64>,
    feed: Option<String>,
    power: Option<String>,
    /// `M4 S0`, with the `I` of Marlin.
    laser: Option<String>,
    /// `M7` or `M8`.
    air: Option<String>,
    /// Height changes since the start.
    z: f64,
}

fn word(line: &str, letter: char) -> Option<&str> {
    line.split_whitespace().find_map(|w| w.strip_prefix(letter))
}

fn is_move(line: &str) -> bool {
    matches!(line.split_whitespace().next(), Some("G0" | "G1"))
        && (word(line, 'X').is_some() || word(line, 'Y').is_some())
}

impl Modal {
    fn read(&mut self, line: &str) {
        let first = line.split_whitespace().next().unwrap_or("");
        match first {
            "M3" | "M4" => self.laser = Some(line.to_owned()),
            "M5" => self.laser = None,
            "M7" | "M8" => self.air = Some(first.to_owned()),
            "M9" => self.air = None,
            "G0" | "G1" => {
                let number = |letter| word(line, letter)?.parse().ok();
                self.x = number('X').or(self.x);
                self.y = number('Y').or(self.y);
                // Only written between G91 and G90.
                self.z += number('Z').unwrap_or(0.0);
            }
            _ => {}
        }
        // Other codes give their own meaning to these letters.
        if !matches!(first, "G0" | "G1" | "M3" | "M4" | "M5") {
            return;
        }
        if let Some(s) = word(line, 'S') {
            self.power = Some(s.to_owned());
        }
        if let Some(f) = word(line, 'F') {
            self.feed = Some(f.to_owned());
        }
    }

    fn position(&self) -> Option<Point> {
        Some(Point::new(self.x?, self.y?))
    }
}

impl Program {
    pub fn new(gcode: &str) -> Self {
        Self {
            lines: gcode
                .lines()
                .filter_map(|l| {
                    let text = l.split(';').next().unwrap_or("").trim();
                    (!text.is_empty()).then(|| text.to_owned())
                })
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The program counts from the place where the head was at the start.
    pub fn starts_at_head(&self) -> bool {
        self.lines.iter().take(10).any(|l| l.starts_with("G92 "))
    }

    /// Box around every move, in program coordinates. The return to the start
    /// is in it.
    pub fn bounds(&self) -> Option<Rect> {
        let mut modal = Modal::default();
        let mut found: Option<Rect> = None;
        for line in &self.lines {
            modal.read(line);
            if let (true, Some(p)) = (is_move(line), modal.position()) {
                let here = Rect::from_points(p, p);
                found = Some(found.map_or(here, |r| r.union_pt(p)));
            }
        }
        found
    }

    /// Program position before a line, for the preview of the restart.
    pub fn position_at(&self, line: usize) -> Option<Point> {
        let mut modal = Modal::default();
        self.lines.iter().take(line).for_each(|l| modal.read(l));
        modal.position()
    }

    /// Line where the job stopped. `accepted` lines were taken by the machine,
    /// but the last ones were still waiting: the last known place of the head,
    /// in program coordinates, tells which ones. A little is burned twice
    /// rather than missed.
    pub fn stopped_at(&self, accepted: usize, head: Option<Point>) -> usize {
        let end = accepted.min(self.len());
        let start = end.saturating_sub(LOOK_BACK);
        let mut modal = Modal::default();
        self.lines.iter().take(start).for_each(|l| modal.read(l));
        let mut best: Option<(f64, usize)> = None;
        for (index, line) in self.lines.iter().enumerate().take(end).skip(start) {
            let from = modal.position();
            modal.read(line);
            let (Some(a), Some(b), Some(head)) = (from, modal.position(), head) else {
                continue;
            };
            if !is_move(line) {
                continue;
            }
            let edge = b - a;
            let length = edge.hypot2();
            let t = if length > 0.0 {
                ((head - a).dot(edge) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = head.distance(a + edge * t);
            // The first of equals, so that nothing is skipped.
            if best.is_none_or(|(d, _)| distance < d - 1e-3) {
                best = Some((distance, index));
            }
        }
        match best {
            Some((distance, index)) if distance <= NEAR_MM => index,
            _ => end.saturating_sub(40),
        }
    }

    /// The rest of the program from a line, ready to run on its own. `None`
    /// when nothing is left to burn.
    pub fn from_line(&self, line: usize) -> Option<String> {
        let rest = self.lines.get(line..)?;
        if !rest.iter().any(|l| l.starts_with("G1")) {
            return None;
        }
        let mut modal = Modal::default();
        self.lines.iter().take(line).for_each(|l| modal.read(l));
        // The settings of the beginning, laser off.
        let mut out: Vec<String> = Vec::new();
        for l in self.lines.iter().take_while(|l| !is_move(l)) {
            // Lines added by the user are kept, but nothing may shine yet.
            if !["M3", "M4", "M7", "M8", "G1"]
                .iter()
                .any(|w| l.starts_with(w))
            {
                out.push(l.clone());
            }
        }
        if line <= out.len() || modal.position().is_none() {
            // Nothing had moved yet.
            return Some(self.lines.join("\n") + "\n");
        }
        out.extend(modal.air.clone());
        let number = crate::gcode::number;
        if let Some(p) = modal.position() {
            out.push(format!("G0 X{} Y{}", number(p.x), number(p.y)));
        }
        if modal.z != 0.0 {
            out.extend([
                "G91".into(),
                format!("G0 Z{}", number(modal.z)),
                "G90".into(),
            ]);
        }
        // At zero: the first cut gives the power back.
        let laser = modal.laser.as_deref().and_then(|l| l.split(" S").next());
        out.extend(laser.map(|l| format!("{l} S0")));
        let mut restored = false;
        for l in rest {
            modal.read(l);
            if restored || !is_move(l) {
                out.push(l.clone());
                continue;
            }
            // The first move says everything again.
            restored = true;
            let p = modal.position()?;
            let word = if l.starts_with("G0") { "G0" } else { "G1" };
            let mut full = format!("{word} X{} Y{}", number(p.x), number(p.y));
            full.extend(modal.power.iter().map(|s| format!(" S{s}")));
            if word == "G1" {
                full.extend(modal.feed.iter().map(|f| format!(" F{f}")));
            } else if modal.feed.is_some() {
                // A rapid move cannot carry it; the next cut must.
                restored = false;
            }
            out.push(full);
        }
        Some(out.join("\n") + "\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{JobOptions, StartMode, generate_toolpath, to_gcode};
    use cb_core::{Command, CommandRegistry, CutLayer, CutMode, LayerId, NewShape, Project};

    /// What a machine burns: segments with their power and speed.
    fn burn(lines: &str) -> Vec<String> {
        let (mut modal, mut out) = (Modal::default(), Vec::new());
        for line in lines.lines() {
            let from = modal.position();
            modal.read(line);
            let on = modal.laser.is_some() && modal.power.as_deref().is_some_and(|s| s != "0");
            if line.starts_with("G1") && on {
                out.push(format!(
                    "{from:?} {:?} {:?} {:?} {:?} {:.3}",
                    modal.position(),
                    modal.power,
                    modal.feed,
                    modal.air,
                    modal.z
                ));
            }
        }
        out
    }

    fn program(start: StartMode) -> Program {
        let mut project = Project::default();
        let mut layer = CutLayer::new(LayerId::Cut(1));
        layer.mode = CutMode::Fill;
        layer.air_assist = true;
        layer.interval_mm = 1.0;
        layer.passes = 2;
        layer.z_step_mm = 0.5;
        let mut cut = CutLayer::new(LayerId::DEFAULT);
        cut.pierce_ms = 200.0;
        let commands = vec![
            Command::UpdateLayer { layer },
            Command::UpdateLayer { layer: cut },
            Command::add(NewShape::rect(LayerId::Cut(1), 20.0, 20.0, 30.0, 12.0)),
            Command::add(NewShape::rect(LayerId::DEFAULT, 60.0, 20.0, 40.0, 40.0)),
        ];
        CommandRegistry::default()
            .execute(&mut project, Command::Batch { commands })
            .unwrap();
        let mut options = JobOptions::new(project.bed.clone());
        options.start = start;
        options.start_gcode = "M106 S9\n".into();
        let toolpath = generate_toolpath(&project, &options).unwrap();
        Program::new(&to_gcode(&toolpath, &options).unwrap())
    }

    #[test]
    fn restarting_anywhere_burns_exactly_the_rest() {
        for start in [StartMode::Absolute, StartMode::CurrentPosition] {
            let program = program(start);
            let whole = burn(&program.lines.join("\n"));
            for line in 0..program.len() {
                let expected = burn_from(&program, line);
                let Some(text) = program.from_line(line) else {
                    assert!(expected.is_empty(), "line {line}");
                    continue;
                };
                assert_eq!(burn(&text), expected, "line {line}");
                assert!(whole.ends_with(&expected));
                // The laser is off until the head is back in place.
                let first = text.lines().position(|l| l.starts_with("G0")).unwrap();
                let head: Vec<&str> = text.lines().take(first).collect();
                assert!(head.contains(&"M5 S0"));
                assert!(head.contains(&"M106 S9"));
                assert!(
                    head.iter()
                        .filter(|l| !l.starts_with("M106"))
                        .all(|l| word(l, 'S').is_none_or(|s| s == "0"))
                );
                let zeros = text.lines().filter(|l| l.starts_with("G92 ")).count();
                assert_eq!(zeros, usize::from(start == StartMode::CurrentPosition));
            }
        }
    }

    fn burn_from(program: &Program, line: usize) -> Vec<String> {
        let before = burn(&program.lines[..line].join("\n")).len();
        burn(&program.lines.join("\n")).split_off(before)
    }

    #[test]
    fn the_head_tells_where_the_job_stopped() {
        let program = program(StartMode::Absolute);
        for line in 12..program.len() {
            let (Some(a), Some(b)) = (program.position_at(line), program.position_at(line + 1))
            else {
                continue;
            };
            if a.distance(b) < 0.5 {
                continue;
            }
            // Twenty more lines were waiting in the machine.
            let found = program.stopped_at(line + 20, Some(a.midpoint(b)));
            assert!(found <= line, "{found} for {line}");
            let at = program.position_at(found).unwrap();
            assert!(at.distance(a) < 45.0);
        }
        assert_eq!(program.stopped_at(50, None), 10);
        assert_eq!(program.stopped_at(50, Some(Point::new(900.0, 900.0))), 10);
        assert!(program.stopped_at(9999, None) < program.len());
    }

    #[test]
    fn nothing_is_left_at_the_end() {
        let program = program(StartMode::Absolute);
        assert_eq!(program.from_line(program.len() - 2), None);
        assert_eq!(program.from_line(program.len() + 5), None);
        assert_eq!(Program::new("; only words\n").from_line(0), None);
    }
}
