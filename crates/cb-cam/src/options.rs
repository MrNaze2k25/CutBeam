//! Job settings, and the change from bed to machine coordinates.

use crate::{CamError, GCodeDialect};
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
    /// Go back to the machine origin, or to the start point, at the end.
    pub return_home: bool,
    /// Largest gap between a curve and the moves that follow it.
    pub tolerance_mm: f64,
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
            return_home: true,
            tolerance_mm: cb_core::geom::DEFAULT_TOLERANCE_MM,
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
        if !self.bed.is_valid() {
            return Err(CamError::BadOption("bed"));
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

    /// Bed point used as program zero.
    pub(crate) fn program_zero(&self, job: Rect) -> Point {
        match self.start {
            StartMode::Absolute => self.zero_on_bed(),
            StartMode::CurrentPosition => self.anchor.point(job),
        }
    }
}
