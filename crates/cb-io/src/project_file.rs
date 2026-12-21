//! The `.cutbeam` format: readable JSON with a version number.

use crate::{IoError, file};
use cb_core::{Project, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const EXTENSION: &str = "cutbeam";
const FORMAT: &str = "cutbeam-project";

#[derive(Serialize)]
struct Outgoing<'a> {
    format: &'a str,
    schema_version: u32,
    app_version: &'a str,
    project: &'a Project,
}

/// Read first, so that a newer file gets a clear message.
#[derive(Deserialize)]
struct Header {
    format: String,
    schema_version: u32,
}

#[derive(Deserialize)]
struct Incoming {
    project: Project,
}

pub fn project_to_json(project: &Project) -> Result<String, IoError> {
    serde_json::to_string_pretty(&Outgoing {
        format: FORMAT,
        schema_version: SCHEMA_VERSION,
        app_version: env!("CARGO_PKG_VERSION"),
        project,
    })
    .map_err(|e| IoError::NotAProject(e.to_string()))
}

pub fn project_from_json(data: &[u8]) -> Result<Project, IoError> {
    let invalid = |e: serde_json::Error| IoError::NotAProject(e.to_string());
    let header: Header = serde_json::from_slice(data).map_err(invalid)?;
    if header.format != FORMAT {
        return Err(IoError::NotAProject(format!("format '{}'", header.format)));
    }
    if header.schema_version > SCHEMA_VERSION {
        return Err(IoError::NewerVersion {
            found: header.schema_version,
            supported: SCHEMA_VERSION,
        });
    }
    let incoming: Incoming = serde_json::from_slice(data).map_err(invalid)?;
    Ok(incoming.project.sanitize()?)
}

pub fn save_project_to_file(project: &Project, path: &Path) -> Result<(), IoError> {
    file::write_atomically(path, project_to_json(project)?.as_bytes())
}

pub fn load_project_from_file(path: &Path) -> Result<Project, IoError> {
    project_from_json(&file::read(path)?)
}
