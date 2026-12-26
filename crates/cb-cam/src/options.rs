//! Job settings, and the change from bed to machine coordinates.

use crate::{CamError, GCodeDialect, TouchUp};
use cb_core::kurbo::{Point, Rect};
use cb_core::{BedConfig, Origin, ShapeId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PowerMode {
    /// `M4`: the controller lowers the power when the head slows down.
    #[default]
    Dynamic,
    /// `M3`: the power stays the same.
    Constant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartMode {
    /// The drawing burns where it sits on the bed. The machine must be homed.
    #[default]
    Absolute,
    /// The head is already on the anchor of the drawing.
    CurrentPosition,
}

/// Point of the drawing placed under the head, for [`StartMode::CurrentPosition`].
/// Each axis goes from 0 (left, bottom) to 2 (right, top).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub x: u8,
    pub y: u8,
}

impl Default for Anchor {
    fn default() -> Self {
        Self { x: 1, y: 1 }
    }
}

impl Anchor {
    pub fn point(self, bounds: Rect) -> Point {
        let part = |i: u8| f64::from(i.min(2)) / 2.0;
        Point::new(
            bounds.x0 + bounds.width() * part(self.x),
            bounds.y0 + bounds.height() * part(self.y),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayerOrder {
    /// Pictures and fills first, cuts last, so that parts do not move.
    #[default]
    EngraveFirst,
    ByNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RotaryKind {
    /// Holds the object by one end and turns it.
    #[default]
    Chuck,
    /// The object lies on turning rollers.
    Rollers,
}

/// Attachment that turns a round object, plugged in place of the Y motor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rotary {
    pub enabled: bool,
    pub kind: RotaryKind,
    pub object_diameter_mm: f64,
    pub roller_diameter_mm: f64,
    /// Y distance that makes the chuck, or a roller, turn once.
    pub travel_per_turn_mm: f64,
    pub reversed: bool,
}

impl Default for Rotary {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: RotaryKind::Chuck,
            object_diameter_mm: 70.0,
            roller_diameter_mm: 20.0,
            travel_per_turn_mm: 40.0,
            reversed: false,
        }
    }
}

impl Rotary {
    /// Length of the drawing that goes once around the object.
    pub fn circumference_mm(&self) -> f64 {
        std::f64::consts::PI * self.object_diameter_mm
    }

    /// Y distance to ask for one millimetre on the surface of the object. It
    /// moves with the rollers, whatever its own size.
    pub fn y_scale(&self) -> f64 {
        let turning = match self.kind {
            RotaryKind::Chuck => self.object_diameter_mm,
            RotaryKind::Rollers => self.roller_diameter_mm,
        };
        let scale = self.travel_per_turn_mm / (std::f64::consts::PI * turning);
        if self.reversed { -scale } else { scale }
    }

    pub fn is_valid(&self) -> bool {
        [
            self.object_diameter_mm,
            self.roller_diameter_mm,
            self.travel_per_turn_mm,
        ]
        .iter()
        .all(|v| (0.5..=10_000.0).contains(v))
    }
}

/// Output that drives the air pump.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AirOutput {
    #[default]
    M8,
    M7,
}

impl AirOutput {
    pub fn word(self) -> &'static str {
        match self {
            Self::M8 => "M8",
            Self::M7 => "M7",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobOptions {
    pub dialect: GCodeDialect,
    pub power_mode: PowerMode,
    /// `S` value of full power.
    pub s_max: f64,
    pub start: StartMode,
    pub anchor: Anchor,
    pub order: LayerOrder,
    /// Speed of moves with the laser off, for the time estimate.
    pub rapid_speed_mm_min: f64,
    pub acceleration_mm_s2: f64,
    pub bed: BedConfig,
    /// Burn these shapes only.
    pub only: Option<Vec<ShapeId>>,
    /// Burn only what the user painted, where the whole job was.
    pub touch_up: Option<TouchUp>,
    /// Go back to the machine origin, or to the start point, at the end.
    pub return_home: bool,
    /// Go to this place of the bed at the end instead.
    pub park: Option<[f64; 2]>,
    /// Holes before the outline around them, so that parts do not move.
    pub inner_first: bool,
    /// Nearest outline next, instead of the order of the drawing.
    pub shortest_path: bool,
    pub air: AirOutput,
    /// Lines added by the user, before and after the job.
    pub start_gcode: String,
    pub end_gcode: String,
    /// Largest gap between a curve and the moves that follow it.
    pub tolerance_mm: f64,
    /// Such a job always starts from the current position.
    pub rotary: Option<Rotary>,
}

impl JobOptions {
    pub fn new(bed: BedConfig) -> Self {
        Self {
            dialect: GCodeDialect::Grbl,
            power_mode: PowerMode::Dynamic,
            s_max: 1000.0,
            start: StartMode::Absolute,
            anchor: Anchor::default(),
            order: LayerOrder::EngraveFirst,
            rapid_speed_mm_min: 6000.0,
            acceleration_mm_s2: 500.0,
            bed,
            only: None,
            touch_up: None,
            return_home: true,
            park: None,
            inner_first: true,
            shortest_path: true,
            air: AirOutput::default(),
            start_gcode: String::new(),
            end_gcode: String::new(),
            tolerance_mm: cb_core::geom::DEFAULT_TOLERANCE_MM,
            rotary: None,
        }
    }

    pub fn validate(&self) -> Result<(), CamError> {
        let positive = |v: f64| v.is_finite() && v > 0.0;
        if !positive(self.s_max) {
            return Err(CamError::BadOption("s_max"));
        }
        if !positive(self.rapid_speed_mm_min) {
            return Err(CamError::BadOption("rapid_speed_mm_min"));
        }
        if !positive(self.acceleration_mm_s2) {
            return Err(CamError::BadOption("acceleration_mm_s2"));
        }
        if !(0.0001..=1.0).contains(&self.tolerance_mm) {
            return Err(CamError::BadOption("tolerance_mm"));
        }
        if self.park.is_some_and(|p| !p.iter().all(|v| v.is_finite())) {
            return Err(CamError::BadOption("park"));
        }
        if let Some(touch) = &self.touch_up
            && !(!touch.strokes.is_empty() && touch.strokes.iter().all(|s| s.is_valid()))
        {
            return Err(CamError::BadOption("touch_up"));
        }
        if !self.bed.is_valid() {
            return Err(CamError::BadOption("bed"));
        }
        if let Some(rotary) = &self.rotary
            && !(rotary.is_valid() && self.start == StartMode::CurrentPosition)
        {
            return Err(CamError::BadOption("rotary"));
        }
        Ok(())
    }

    /// Where the machine zero sits on the bed.
    pub fn zero_on_bed(&self) -> Point {
        let (w, h) = (self.bed.width_mm, self.bed.height_mm);
        match self.bed.origin {
            Origin::FrontLeft => Point::new(0.0, 0.0),
            Origin::FrontRight => Point::new(w, 0.0),
            Origin::RearLeft => Point::new(0.0, h),
            Origin::RearRight => Point::new(w, h),
            Origin::Center => Point::new(w / 2.0, h / 2.0),
        }
    }

    /// Direction of the machine axes seen from the bed. Coordinates grow when
    /// moving away from the origin corner.
    pub fn axis_signs(&self) -> (f64, f64) {
        match self.bed.origin {
            Origin::FrontLeft | Origin::Center => (1.0, 1.0),
            Origin::FrontRight => (-1.0, 1.0),
            Origin::RearLeft => (1.0, -1.0),
            Origin::RearRight => (-1.0, -1.0),
        }
    }

    /// Bed coordinates to machine coordinates, `zero` being the bed point that
    /// the machine calls (0, 0).
    pub fn to_machine(&self, p: Point, zero: Point) -> Point {
        let (sx, sy) = self.axis_signs();
        Point::new((p.x - zero.x) * sx, (p.y - zero.y) * sy)
    }

    /// Machine coordinates to bed coordinates, for the head position.
    pub fn to_bed(&self, p: Point) -> Point {
        let zero = self.zero_on_bed();
        let (sx, sy) = self.axis_signs();
        Point::new(zero.x + p.x * sx, zero.y + p.y * sy)
    }

    /// Machine Y for one millimetre of drawing: 1 without a rotary.
    pub fn y_scale(&self) -> f64 {
        self.rotary.as_ref().map_or(1.0, Rotary::y_scale)
    }

    /// Bed point used as program zero.
    pub(crate) fn program_zero(&self, job: Rect) -> Point {
        match self.start {
            StartMode::Absolute => self.zero_on_bed(),
            StartMode::CurrentPosition => self.anchor.point(job),
        }
    }
}
