//! Installs and removes a small fake program, in its own folders and its own
//! registry key.
#![cfg(windows)]

use cb_deploy::setup::{PROGRAM, UNINSTALLER};
use cb_deploy::{Plan, SetupError, System, install, uninstall, update};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

struct Place {
    root: PathBuf,
    system: System,
}

impl Place {
    fn new(name: &str) -> Self {
        // Accents and spaces, as in many real user names.
        let root = std::env::temp_dir().join(format!("cutbeam é {name} {}", std::process::id()));
        let system = System {
            registry: format!("Software\\CutBeam-test-{name}-{}", std::process::id()),
            start_menu: root.join("start"),
            desktop: root.join("desk"),
            settings: root.join("settings"),
        };
        for folder in [&system.start_menu, &system.desktop, &system.settings] {
            std::fs::create_dir_all(folder).unwrap();
        }
        Self { root, system }
    }

    fn plan(&self) -> Plan {
        Plan {
            folder: self.root.join("app"),
            desktop_shortcut: true,
            open_projects: true,
        }
    }

    fn value(&self, key: &str, name: &str) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(format!("{}\\{key}", self.system.registry))
            .ok()?
            .get_value(name)
            .ok()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.system.registry);
    }
}

fn payload(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        let options = zip::write::SimpleFileOptions::default();
        archive.start_file(*name, options).unwrap();
        archive.write_all(data).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

const UNINSTALL: &str = "Microsoft\\Windows\\CurrentVersion\\Uninstall\\CutBeam";

#[test]
fn install_update_and_remove() {
    let place = Place::new("cycle");
    let plan = place.plan();
    let mut seen = Vec::new();
    let first = payload(&[(PROGRAM, b"one"), ("LICENSE", b"text")]);
    install(&plan, &place.system, &first, &mut |p| seen.push(p)).unwrap();
    assert!(seen.windows(2).all(|w| w[0] <= w[1]) && seen.last() == Some(&1.0));
    assert_eq!(
        files(&plan.folder),
        ["LICENSE", PROGRAM, "installed.json", UNINSTALLER]
    );
    assert!(place.system.start_menu.join("CutBeam.lnk").exists());
    assert!(place.system.desktop.join("CutBeam.lnk").exists());
    assert_eq!(place.system.installed_folder(), Some(plan.folder.clone()));
    let command = place.value(UNINSTALL, "UninstallString").unwrap();
    assert!(command.starts_with('"') && command.ends_with("--uninstall"));
    let open = "Classes\\CutBeam.Project\\shell\\open\\command";
    assert!(
        place
            .value(open, "")
            .unwrap()
            .ends_with("cutbeam.exe\" \"%1\"")
    );

    // An update replaces the program.
    let second = payload(&[(PROGRAM, b"two"), ("LICENSE", b"text")]);
    install(&plan, &place.system, &second, &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(plan.folder.join(PROGRAM)).unwrap(), b"two");

    // The user's own files survive, settings included unless asked.
    std::fs::write(plan.folder.join("mine.cutbeam"), "mine").unwrap();
    std::fs::write(place.system.settings.join("settings.json"), "{}").unwrap();
    uninstall(&plan.folder, &place.system, false, &mut |_| {}).unwrap();
    assert_eq!(files(&plan.folder), ["mine.cutbeam"]);
    assert!(files(&place.system.start_menu).is_empty());
    assert!(files(&place.system.desktop).is_empty());
    assert!(place.system.settings.join("settings.json").exists());
    assert_eq!(place.value(UNINSTALL, "DisplayName"), None);
    assert_eq!(place.value("Classes\\.cutbeam", ""), None);
    assert!(matches!(
        uninstall(&plan.folder, &place.system, false, &mut |_| {}),
        Err(SetupError::NotInstalled)
    ));
}

#[test]
fn settings_go_only_when_asked() {
    let place = Place::new("settings");
    let plan = Plan {
        desktop_shortcut: false,
        ..place.plan()
    };
    install(
        &plan,
        &place.system,
        &payload(&[(PROGRAM, b"x")]),
        &mut |_| {},
    )
    .unwrap();
    assert!(files(&place.system.desktop).is_empty());
    std::fs::write(place.system.settings.join("settings.json"), "{}").unwrap();
    std::fs::write(place.system.settings.join("feedback-1.md"), "note").unwrap();
    uninstall(&plan.folder, &place.system, true, &mut |_| {}).unwrap();
    assert!(!plan.folder.exists());
    assert_eq!(files(&place.system.settings), ["feedback-1.md"]);
}

#[test]
fn a_file_type_taken_by_another_program_is_left_alone() {
    let place = Place::new("type");
    let plan = place.plan();
    install(
        &plan,
        &place.system,
        &payload(&[(PROGRAM, b"x")]),
        &mut |_| {},
    )
    .unwrap();
    let key = format!("{}\\Classes\\.cutbeam", place.system.registry);
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(key)
        .unwrap();
    key.set_value("", &"Other.App").unwrap();
    uninstall(&plan.folder, &place.system, false, &mut |_| {}).unwrap();
    assert_eq!(
        place.value("Classes\\.cutbeam", "").as_deref(),
        Some("Other.App")
    );
}

#[test]
fn a_running_program_stops_everything_early() {
    use std::os::windows::fs::OpenOptionsExt;
    let place = Place::new("running");
    let plan = place.plan();
    let data = payload(&[(PROGRAM, b"x"), ("LICENSE", b"old")]);
    install(&plan, &place.system, &data, &mut |_| {}).unwrap();
    // Nobody else may write or delete, like a program in use.
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(plan.folder.join(PROGRAM))
        .unwrap();
    let newer = payload(&[(PROGRAM, b"y"), ("LICENSE", b"new")]);
    let update = install(&plan, &place.system, &newer, &mut |_| {});
    assert!(matches!(update, Err(SetupError::Running)), "{update:?}");
    assert_eq!(std::fs::read(plan.folder.join("LICENSE")).unwrap(), b"old");
    let removal = uninstall(&plan.folder, &place.system, false, &mut |_| {});
    assert!(matches!(removal, Err(SetupError::Running)), "{removal:?}");
    assert!(place.system.start_menu.join("CutBeam.lnk").exists());
    drop(lock);
    uninstall(&plan.folder, &place.system, false, &mut |_| {}).unwrap();
    assert!(!plan.folder.exists());
}

#[test]
fn an_update_waits_and_keeps_the_choices() {
    use std::os::windows::fs::OpenOptionsExt;
    let place = Place::new("update");
    let plan = Plan {
        desktop_shortcut: false,
        open_projects: false,
        ..place.plan()
    };
    let old = payload(&[(PROGRAM, b"old")]);
    install(&plan, &place.system, &old, &mut |_| {}).unwrap();
    let program = plan.folder.join(PROGRAM);
    let hold = || {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&program)
            .unwrap()
    };
    let new = payload(&[(PROGRAM, b"new")]);
    let run = |ms| {
        let patience = Duration::from_millis(ms);
        update(&plan.folder, &place.system, &new, patience, &mut |_| {})
    };

    let lock = hold();
    assert!(matches!(run(200), Err(SetupError::Running)));
    assert_eq!(std::fs::read(&program).unwrap(), b"old");
    // CutBeam closes a little later.
    let closing = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        drop(lock);
    });
    run(20_000).unwrap();
    closing.join().unwrap();
    assert_eq!(std::fs::read(&program).unwrap(), b"new");
    assert!(files(&place.system.desktop).is_empty());
    assert_eq!(place.value("Classes\\.cutbeam", ""), None);
    assert_eq!(
        files(&plan.folder),
        [PROGRAM, "installed.json", UNINSTALLER]
    );
}

#[test]
fn a_portable_copy_is_updated_in_place() {
    let place = Place::new("portable");
    let folder = place.root.join("usb");
    std::fs::create_dir_all(folder.join("data")).unwrap();
    std::fs::write(folder.join(PROGRAM), "old").unwrap();
    std::fs::write(folder.join("data/settings.json"), "{}").unwrap();
    let new = payload(&[("LICENSE", b"text"), (PROGRAM, b"new")]);
    let run = || {
        update(
            &folder,
            &place.system,
            &new,
            Duration::from_secs(5),
            &mut |_| {},
        )
    };
    // Any other folder is refused.
    assert!(matches!(run(), Err(SetupError::NotInstalled)));
    std::fs::write(folder.join("portable.txt"), "note").unwrap();
    run().unwrap();
    assert_eq!(std::fs::read(folder.join(PROGRAM)).unwrap(), b"new");
    assert_eq!(files(&folder), ["LICENSE", PROGRAM, "data", "portable.txt"]);
    assert!(files(&place.system.start_menu).is_empty());
    assert_eq!(place.value(UNINSTALL, "DisplayName"), None);
}

#[test]
fn bad_payloads_write_nothing() {
    let place = Place::new("bad");
    let plan = place.plan();
    for data in [
        vec![],
        b"not a zip".to_vec(),
        payload(&[("LICENSE", b"x")]),
        payload(&[(PROGRAM, b"x"), ("../evil.txt", b"x")]),
    ] {
        assert!(install(&plan, &place.system, &data, &mut |_| {}).is_err());
        assert!(!plan.folder.exists());
    }
}
