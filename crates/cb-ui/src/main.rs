// No console window next to the program in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Result, bail};
use cb_mcp::Permissions;
use std::path::PathBuf;

const HELP: &str = "CutBeam

  cutbeam [file.cutbeam]          open the window
  cutbeam --mcp [file.cutbeam]    serve an AI agent on stdin and stdout

Options for --mcp:
  --allow-edit    let the agent change the project
";

fn main() -> Result<()> {
    let mut file: Option<PathBuf> = None;
    let mut mcp = false;
    let mut permissions = Permissions::default();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("--mcp") => mcp = true,
            Some("--allow-edit") => permissions.edit = true,
            Some("--help" | "-h") => {
                print!("{HELP}");
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("cutbeam {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some(other) if other.starts_with("--") => bail!("unknown option {other}\n\n{HELP}"),
            _ => file = Some(argument.into()),
        }
    }
    if mcp {
        cb_ui::run_stdio(file.as_deref(), permissions)
    } else {
        cb_ui::run_window(file)
    }
}
