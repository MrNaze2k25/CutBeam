//! Core of CutBeam: project model, geometry and undoable commands.
//!
//! Lengths are millimetres and the Y axis points up. Every change to a
//! [`Project`] goes through [`CommandRegistry::execute`].
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod boxes;
pub mod command;
pub mod cutout;
pub mod geom;
pub mod hinge;
pub mod image;
pub mod jig;
pub mod layer;
pub mod nest;
pub mod photo;
pub mod project;
pub mod puzzle;
pub mod qr;
pub mod shape;
pub mod stencil;
pub mod template;
pub mod text;
pub mod tiles;
pub mod trace;
pub mod trim;
pub mod units;

pub use command::{
    AlignMode, Axis, BooleanOp, Command, CommandError, CommandRegistry, OffsetCorner, Outcome,
    StackOrder,
};
pub use image::{DitherMode, ImageData};
pub use kurbo;
pub use layer::{CutLayer, CutMode, LayerError, LayerId};
pub use project::{BedConfig, Origin, Page, Project, SCHEMA_VERSION, VariableData};
pub use shape::{NewShape, Shape, ShapeError, ShapeId, ShapeKind};
pub use text::{AlignX, AlignY, FontBook, TextError, TextShape, TextSpec};
