//! Writing G-code. The laser is off at the start, at the end, and during every
//! rapid move.

use crate::CamError;
use crate::options::{JobOptions, PowerMode, StartMode};
use crate::toolpath::{Dwell, Move, Toolpath};
use cb_core::kurbo::{Point, Rect};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GCodeDialect {
    /// GRBL 1.1, grblHAL and FluidNC.
    #[default]
    Grbl,
    /// Marlin 2 with inline laser power.
    Marlin,
}

struct Writer<'a> {
    out: String,
    options: &'a JobOptions,
    zero: Point,
    at: Point,
    x: String,
    y: String,
    feed: String,
    power: String,
}

/// Fixed point with three decimals and no trailing zeros.
pub(crate) fn number(v: f64) -> String {
    let mut text = format!("{v:.3}");
    let kept = text.trim_end_matches('0').trim_end_matches('.').len();
    text.truncate(kept);
    if text == "-0" { "0".into() } else { text }
}

impl<'a> Writer<'a> {
    fn new(options: &'a JobOptions, zero: Point) -> Self {
        Self {
            out: String::new(),
            options,
            zero,
            at: zero,
            x: String::new(),
            y: String::new(),
            feed: String::new(),
            power: String::new(),
        }
    }

    fn line(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn header(&mut self) {
        self.line("; CutBeam");
        self.line("G21");
        self.line("G90");
        if self.options.dialect == GCodeDialect::Grbl {
            self.line("G94");
        }
        self.line("M5 S0");
        if self.options.start == StartMode::CurrentPosition {
            self.line("G92 X0 Y0");
        }
    }

    /// Lines written by the user. The laser is off after them, whatever they
    /// did.
    fn own_lines(&mut self, text: &str) {
        let mut some = false;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            self.line(line);
            some = true;
        }
        if some {
            self.line("M5 S0");
        }
    }

    fn lower(&mut self, by: f64) {
        self.line("G91");
        self.line(&format!("G0 Z{}", number(-by)));
        self.line("G90");
    }

    fn dwell(&mut self, d: &Dwell) {
        let power = number((f64::from(d.power_pct) / 100.0 * self.options.s_max).round());
        self.feed = number(f64::from(d.speed_mm_min));
        // A still beam only shines after a G1, and in constant power.
        self.line(&format!("G1 F{}", self.feed));
        self.line(&format!("M3 S{power}"));
        self.line(&match self.options.dialect {
            GCodeDialect::Grbl => format!("G4 P{}", number(f64::from(d.seconds))),
            GCodeDialect::Marlin => format!("G4 P{:.0}", d.seconds * 1000.0),
        });
        self.line("M5 S0");
        self.line(self.laser_on_word());
        self.power = "0".into();
    }

    fn laser_on_word(&self) -> &'static str {
        match (self.options.dialect, self.options.power_mode) {
            (GCodeDialect::Grbl, PowerMode::Dynamic) => "M4 S0",
            (GCodeDialect::Grbl, PowerMode::Constant) => "M3 S0",
            (GCodeDialect::Marlin, PowerMode::Dynamic) => "M4 I S0",
            (GCodeDialect::Marlin, PowerMode::Constant) => "M3 I S0",
        }
    }

    fn footer(&mut self) {
        self.line("M5 S0");
        self.line("M9");
        match self.options.park {
            Some([x, y]) if self.options.start == StartMode::Absolute => {
                self.travel("G0", Point::new(x, y), 0.0, None);
            }
            _ if self.options.return_home => self.line("G0 X0 Y0"),
            _ => {}
        }
        self.own_lines(&self.options.end_gcode);
        if self.options.start == StartMode::CurrentPosition {
            self.line("G92.1");
        }
    }

    /// Writes a move with only the words that changed.
    fn travel(&mut self, word: &str, to: Point, power_pct: f64, feed: Option<f64>) {
        let scale = self.options.y_scale();
        let mut p = self.options.to_machine(to, self.zero);
        p.y *= scale;
        let step = to - self.at;
        // The speed is the one on the drawing, not the one of the motors.
        let stretch = if step.hypot2() > 0.0 {
            step.x.hypot(step.y * scale) / step.hypot()
        } else {
            1.0
        };
        let feed = feed.map(|f| (f * stretch).max(1.0));
        let (x, y) = (number(p.x), number(p.y));
        // Rounding up must not go over the maximum.
        let s = number((power_pct / 100.0 * self.options.s_max).round());
        let mut line = String::from(word);
        if x != self.x {
            let _ = write!(line, " X{x}");
        }
        if y != self.y {
            let _ = write!(line, " Y{y}");
        }
        if line.len() == word.len() {
            // Shorter than the resolution: nothing to do.
            return;
        }
        if s != self.power {
            let _ = write!(line, " S{s}");
            self.power = s;
        }
        if let Some(feed) = feed.map(number)
            && feed != self.feed
        {
            let _ = write!(line, " F{feed}");
            self.feed = feed;
        }
        self.at = to;
        (self.x, self.y) = (x, y);
        self.line(&line);
    }
}

pub fn to_gcode(toolpath: &Toolpath, options: &JobOptions) -> Result<String, CamError> {
    options.validate()?;
    let bounds = toolpath.placed_bounds().ok_or(CamError::NothingToBurn)?;
    let mut w = Writer::new(options, options.program_zero(bounds));
    w.header();
    w.own_lines(&options.start_gcode);
    let mut air = false;
    let mut depth = 0.0;
    for block in &toolpath.blocks {
        w.line(&format!("; {} pass {}", block.layer, block.pass));
        if block.air_assist != air {
            air = block.air_assist;
            w.line(if air { options.air.word() } else { "M9" });
        }
        if (block.depth_mm - depth).abs() > 1e-6 {
            w.lower(block.depth_mm - depth);
            depth = block.depth_mm;
        }
        let on = w.laser_on_word();
        w.line(on);
        w.power = "0".into();
        for m in &block.moves {
            match m {
                Move::Rapid(r) => w.travel("G0", r.to, 0.0, None),
                Move::Dwell(d) => w.dwell(d),
                Move::Cut(c) => w.travel(
                    "G1",
                    c.to,
                    f64::from(c.power_pct),
                    Some(f64::from(c.speed_mm_min)),
                ),
            }
        }
        w.line("M5 S0");
        w.power = "0".into();
    }
    if depth > 0.0 {
        w.lower(-depth);
    }
    w.footer();
    Ok(w.out)
}

/// Goes around `bounds` with the laser off, to check the position of the job.
pub fn frame_gcode(
    bounds: Rect,
    speed_mm_min: f64,
    options: &JobOptions,
) -> Result<String, CamError> {
    options.validate()?;
    if !(bounds.is_finite() && speed_mm_min.is_finite() && speed_mm_min > 0.0) {
        return Err(CamError::BadOption("frame"));
    }
    let zero = options.program_zero(bounds);
    let mut w = Writer::new(options, zero);
    w.header();
    w.power = "0".into();
    let corners = [
        (bounds.x0, bounds.y0),
        (bounds.x1, bounds.y0),
        (bounds.x1, bounds.y1),
        (bounds.x0, bounds.y1),
        (bounds.x0, bounds.y0),
    ];
    for corner in corners {
        w.travel("G1", corner.into(), 0.0, Some(speed_mm_min));
    }
    if options.start == StartMode::CurrentPosition {
        w.travel("G1", zero, 0.0, Some(speed_mm_min));
        w.line("G92.1");
    }
    Ok(w.out)
}
