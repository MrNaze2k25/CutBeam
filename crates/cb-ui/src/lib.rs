//! CutBeam desktop application.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod actions;
pub mod app;
mod art;
mod bars;
mod bending;
mod canvas;
pub mod checks;
mod clock;
pub mod cutout;
pub mod dialogs;
pub mod estimate;
mod feedback;
pub mod history;
pub mod i18n;
mod icons;
mod jobs;
mod laser_panels;
mod machine_panels;
pub mod making;
pub mod models;
mod nodes;
mod panels;
pub mod photo;
mod preview;
mod quick;
pub mod retouch;
mod scene;
mod selling;
pub mod settings;
mod settings_window;
pub mod splitting;
pub mod state;
pub mod stock;
pub mod surface;
pub mod test_photo;
mod theme;
pub mod tune;
pub mod unfinished;
pub mod update;
mod view;
mod widgets;

pub use app::App;
pub use settings::Folder;

use anyhow::{Context, Result, anyhow};
use cb_mcp::{McpServer, Permissions, SharedWorkspace, Workspace, serve_stdio};
use eframe::egui;
use std::path::{Path, PathBuf};

/// Opens the window and returns when it is closed.
pub fn run_window(file: Option<PathBuf>) -> Result<()> {
    update::clean();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CutBeam")
            .with_app_id("cutbeam")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([980.0, 620.0])
            .with_icon(cb_brand::logo::logo_pixels(128)),
        ..Default::default()
    };
    eframe::run_native(
        "CutBeam",
        options,
        Box::new(move |cc| {
            let app = App::new(&cc.egui_ctx, Folder::standard(), file.as_deref());
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow!("{e}"))
}

/// Serves an agent on the standard input and output, without a window.
pub fn run_stdio(file: Option<&Path>, permissions: Permissions) -> Result<()> {
    let folder = Folder::standard();
    let settings = settings::AppSettings::load(&folder);
    let project = match file {
        Some(path) => cb_io::load_project_from_file(path)
            .with_context(|| format!("cannot open {}", path.display()))?,
        None => cb_core::Project::default(),
    };
    let mut workspace = Workspace::new(project, settings.job, app::load_catalog(&folder));
    workspace.path = file.map(Path::to_owned);
    let server = McpServer::new(SharedWorkspace::new(workspace), permissions);
    let (input, output) = (std::io::stdin(), std::io::stdout());
    serve_stdio(&server, input.lock(), output.lock())?;
    Ok(())
}
