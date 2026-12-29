//! From a project to laser moves, statistics and G-code.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod check;
mod fill;
pub mod gcode;
mod line;
pub mod material_test;
mod options;
pub mod price;
mod raster;
pub mod read_test;
mod resume;
mod screen;
pub mod stats;
mod toolpath;
mod touch_up;

pub use check::{Fix, Issue, IssueKind, Need, check};
pub use gcode::{GCodeDialect, frame_gcode, to_gcode};
pub use material_test::MaterialTest;
pub use options::{
    AirOutput, Anchor, JobOptions, LayerOrder, PowerMode, Rotary, RotaryKind, StartMode,
};
pub use raster::{Dots, picture_dots};
pub use resume::Program;
pub use stats::{JobStats, Timeline};
pub use toolpath::{
    Block, CutSegment, Dwell, Move, RapidMove, Toolpath, Warning, generate_toolpath,
};
pub use touch_up::{Stroke, TouchUp};

/// Moves one job may hold. Beyond it, the settings are almost surely wrong.
pub const MAX_MOVES: usize = 12_000_000;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CamError {
    #[error("there is nothing to burn: no shape on an active layer")]
    NothingToBurn,
    #[error("the painted area holds nothing to burn again")]
    NothingPainted,
    #[error(
        "the job is too large: raise the line interval of layer {0} or make the drawing smaller"
    )]
    TooLarge(cb_core::LayerId),
    #[error("the job setting {0} is not valid")]
    BadOption(&'static str),
    #[error(transparent)]
    Layer(#[from] cb_core::LayerError),
    #[error(transparent)]
    Text(#[from] cb_core::TextError),
}
