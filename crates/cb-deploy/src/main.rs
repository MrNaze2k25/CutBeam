//! `cutbeam-setup.exe`, also copied as `uninstall.exe` beside the program.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    windows::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This installer is for Windows.");
}

#[cfg(windows)]
mod windows {
    use anyhow::{Result, anyhow, bail};
    use cb_deploy::window::{Job, Lang, PATIENCE, SIZE, Window};
    use cb_deploy::{Plan, System, install, uninstall, update};
    use eframe::egui;
    use std::path::PathBuf;

    static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));

    /// `--silent`, `--uninstall`, `--no-desktop`, `--dir FOLDER`.
    ///
    /// CutBeam itself runs `--update --dir FOLDER --lang fr --open PROJECT`.
    pub fn run() -> Result<()> {
        let (mut job, mut silent, mut desktop) = (Job::Install, false, true);
        let mut folder: Option<PathBuf> = None;
        let (mut lang, mut project) = (Lang::Fr, None);
        let mut arguments = std::env::args_os().skip(1);
        while let Some(argument) = arguments.next() {
            match argument.to_str() {
                Some("--uninstall") => job = Job::Uninstall,
                Some("--update") => job = Job::Update,
                Some("--lang") => {
                    if arguments.next().is_some_and(|l| l == "en") {
                        lang = Lang::En;
                    }
                }
                Some("--open") => project = arguments.next().map(PathBuf::from),
                Some("--silent") => silent = true,
                Some("--no-desktop") => desktop = false,
                Some("--dir") => folder = arguments.next().map(PathBuf::from),
                _ => bail!("unknown option {}", argument.to_string_lossy()),
            }
        }
        let system = System::current();
        let folder = folder.unwrap_or_else(|| match job {
            Job::Install | Job::Update => system.default_folder(),
            // The uninstaller sits beside the program it removes.
            Job::Uninstall => std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(PathBuf::from))
                .filter(|dir| dir.join("installed.json").exists())
                .unwrap_or_else(|| system.default_folder()),
        });
        if silent {
            let result = match job {
                Job::Install => {
                    let plan = Plan {
                        folder,
                        desktop_shortcut: desktop,
                        open_projects: true,
                    };
                    install(&plan, &system, PAYLOAD, &mut |_| {})
                }
                Job::Update => update(&folder, &system, PAYLOAD, PATIENCE, &mut |_| {}),
                Job::Uninstall => uninstall(&folder, &system, false, &mut |_| {}),
            };
            return result.map_err(Into::into);
        }
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("CutBeam")
                .with_inner_size(SIZE)
                .with_resizable(false)
                .with_maximize_button(false)
                .with_decorations(false)
                .with_icon(cb_brand::logo::logo_pixels(128)),
            centered: true,
            ..Default::default()
        };
        eframe::run_native(
            "CutBeam setup",
            options,
            Box::new(move |cc| {
                let mut window = Window::new(&cc.egui_ctx, job, folder, system, PAYLOAD);
                window.lang = lang;
                window.project = project;
                if job == Job::Update {
                    window.start(&cc.egui_ctx);
                }
                Ok(Box::new(window))
            }),
        )
        .map_err(|e| anyhow!("{e}"))
    }
}
