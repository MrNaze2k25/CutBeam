//! Reading and writing files: `.cutbeam` projects, SVG, DXF and pictures.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod dither;
pub mod dxf;
mod file;
mod import;
pub mod picture;
pub mod project_file;
pub mod series;
pub mod svg;

pub use file::write_atomically;
pub use import::{ImportKind, Imported, import_file};
pub use project_file::{load_project_from_file, save_project_to_file};

use std::path::PathBuf;

/// Files above this size are refused.
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum IoError {
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0}: the file is too large")]
    TooLarge(PathBuf),
    #[error("this is not a CutBeam project: {0}")]
    NotAProject(String),
    #[error(
        "this project was saved by a newer CutBeam (format {found}, this version reads up to {supported})"
    )]
    NewerVersion { found: u32, supported: u32 },
    #[error("the project holds invalid data: {0}")]
    InvalidProject(#[from] cb_core::project::ProjectError),
    #[error("the SVG file could not be read: {0}")]
    Svg(String),
    #[error("the DXF file could not be read: {0}")]
    Dxf(String),
    #[error("the picture could not be read: {0}")]
    Picture(String),
    #[error("the file holds nothing to import")]
    Empty,
    #[error("the file type '{0}' is not supported")]
    UnknownType(String),
}
