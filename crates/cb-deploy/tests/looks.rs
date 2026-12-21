//! The installer window, without opening it. `CUTBEAM_SHOTS=folder` writes
//! pictures of every page.
#![cfg(windows)]

use cb_deploy::System;
use cb_deploy::window::{Job, Lang, SIZE, Window};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn payload() -> &'static [u8] {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file("cutbeam.exe", options).unwrap();
    archive.write_all(b"fake").unwrap();
    archive.finish().unwrap().into_inner().leak()
}

fn open(job: Job, folder: PathBuf, system: System) -> Harness<'static, Window> {
    let mut builder = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 30.0)
        .with_max_steps(400);
    if std::env::var_os("CUTBEAM_SHOTS").is_some() {
        builder = builder.wgpu();
    }
    let mut harness =
        builder.build_eframe(move |cc| Window::new(&cc.egui_ctx, job, folder, system, payload()));
    harness.run_steps(3);
    harness
}

fn shot(harness: &mut Harness<'_, Window>, name: &str) {
    if let Some(folder) = std::env::var_os("CUTBEAM_SHOTS") {
        let path = PathBuf::from(folder).join(format!("setup-{name}.png"));
        harness.render().unwrap().save(path).unwrap();
    }
}

fn finish(harness: &mut Harness<'_, Window>, name: &str) {
    let end = Instant::now() + Duration::from_secs(40);
    let mut steps = 0;
    while !harness.state().is_done() {
        assert!(Instant::now() < end, "timeout");
        harness.step();
        steps += 1;
        if steps == 24 {
            shot(harness, &format!("{name}-working"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.run_steps(2);
    shot(harness, &format!("{name}-done"));
}

#[test]
fn the_whole_story_in_the_window() {
    let root = std::env::temp_dir().join(format!("cutbeam-looks-{}", std::process::id()));
    let system = System {
        registry: format!("Software\\CutBeam-looks-{}", std::process::id()),
        start_menu: root.join("start"),
        desktop: root.join("desk"),
        settings: root.join("settings"),
    };
    for folder in [&system.start_menu, &system.desktop] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let app = root.join("app");
    let shown = PathBuf::from("C:\\Users\\Camille\\AppData\\Local\\Programs\\CutBeam");
    let mut picture = open(Job::Install, shown, system.clone());
    shot(&mut picture, "welcome");
    picture.state_mut().lang = Lang::En;
    picture.run_steps(2);
    shot(&mut picture, "welcome-en");

    let mut wrong = open(Job::Install, PathBuf::from("CutBeam"), system.clone());
    wrong.get_by_label("Installer").click();
    let end = Instant::now() + Duration::from_secs(10);
    while wrong.query_by_label("Réessayer").is_none() {
        assert!(Instant::now() < end, "timeout");
        wrong.step();
    }
    shot(&mut wrong, "failed");

    let mut window = open(Job::Install, app.clone(), system.clone());
    window.get_by_label("Installer").click();
    finish(&mut window, "install");
    assert!(app.join("cutbeam.exe").exists());
    assert!(window.query_by_label("Terminer").is_some());

    let mut window = open(Job::Install, app.clone(), system.clone());
    assert!(window.query_by_label("Mettre à jour").is_some());
    drop(window);

    window = open(Job::Uninstall, app.clone(), system.clone());
    shot(&mut window, "remove");
    window.get_by_label("Désinstaller").click();
    finish(&mut window, "remove");
    assert!(!app.exists());
    let _ = std::fs::remove_dir_all(&root);
    let _ = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .delete_subkey_all(&system.registry);
}
