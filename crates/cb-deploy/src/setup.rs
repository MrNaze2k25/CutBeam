//! What the installer does to the computer.
//!
//! Everything goes in the user's own folders and registry. Removing CutBeam
//! only deletes files that the installer wrote, by name.

use serde::{Deserialize, Serialize};
use std::io::{self, Cursor, ErrorKind, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROGRAM: &str = "cutbeam.exe";
pub const UNINSTALLER: &str = "uninstall.exe";
/// Beside a portable copy, which has no shortcut and no registry key.
const PORTABLE_MARK: &str = "portable.txt";
const RECORD: &str = "installed.json";
const SHORTCUT: &str = "CutBeam.lnk";
const FILE_TYPE: &str = "CutBeam.Project";
const EXTENSION: &str = ".cutbeam";
/// Files CutBeam keeps in the settings folder. Feedback notes are not listed:
/// the user wrote them.
const SETTINGS: [&str; 3] = ["settings.json", "backup.cutbeam", "machines_online.json"];
/// Do not flash a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("this installer holds no files")]
    EmptyPayload,
    #[error("the files of this installer are damaged: {0}")]
    BadPayload(String),
    #[error("CutBeam is running")]
    Running,
    #[error("the folder must be a full path, not the root of a disk")]
    BadFolder,
    #[error("CutBeam is not installed in this folder")]
    NotInstalled,
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    #[error("Windows registry: {0}")]
    Registry(io::Error),
    #[error("the shortcut could not be created: {0}")]
    Shortcut(String),
}

/// Where Windows keeps the things that go around a program.
#[derive(Debug, Clone)]
pub struct System {
    /// Registry key, under the current user, that holds the others.
    pub registry: String,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    pub settings: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub folder: PathBuf,
    pub desktop_shortcut: bool,
    pub open_projects: bool,
}

/// Kept beside the program, to remove exactly what was added.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: String,
    files: Vec<String>,
    shortcuts: Vec<PathBuf>,
}

fn file_error(path: &Path) -> impl Fn(io::Error) -> SetupError + '_ {
    move |source| SetupError::File {
        path: path.to_owned(),
        source,
    }
}

fn powershell(script: &str, values: &[(&str, &Path)]) -> io::Result<String> {
    // Values go through the environment, so no name can become code.
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .envs(values.iter().map(|(k, v)| (*k, v.as_os_str())))
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let text = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(io::Error::other(text))
    }
}

impl System {
    pub fn current() -> Self {
        let from = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .unwrap_or_default()
        };
        let roaming = from("APPDATA");
        // The desktop may have moved, for example to a synchronised folder.
        let desktop = powershell(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; [Environment]::GetFolderPath('Desktop')",
            &[],
        );
        Self {
            registry: "Software".into(),
            start_menu: roaming.join("Microsoft/Windows/Start Menu/Programs"),
            desktop: desktop
                .ok()
                .filter(|d| !d.is_empty())
                .map_or_else(|| from("USERPROFILE").join("Desktop"), PathBuf::from),
            settings: roaming.join("CutBeam"),
        }
    }

    fn uninstall_key(&self) -> String {
        format!(
            "{}\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\CutBeam",
            self.registry
        )
    }

    fn class_key(&self, name: &str) -> String {
        format!("{}\\Classes\\{name}", self.registry)
    }

    /// Folder of the installed version, if there is one.
    pub fn installed_folder(&self) -> Option<PathBuf> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(self.uninstall_key())
            .ok()?;
        let folder: String = key.get_value("InstallLocation").ok()?;
        let folder = PathBuf::from(folder);
        folder.join(RECORD).exists().then_some(folder)
    }

    pub fn default_folder(&self) -> PathBuf {
        self.installed_folder().unwrap_or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join("Programs")
                .join("CutBeam")
        })
    }
}

fn check_folder(folder: &Path) -> Result<(), SetupError> {
    if folder.is_absolute() && folder.parent().is_some() {
        Ok(())
    } else {
        Err(SetupError::BadFolder)
    }
}

/// A file name without any folder.
fn is_plain(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(std::path::Component::Normal(_)))
        && parts.next().is_none()
        && !name.contains([':', '/', '\\'])
}

fn unpack(payload: &[u8]) -> Result<Vec<(String, Vec<u8>)>, SetupError> {
    if payload.is_empty() {
        return Err(SetupError::EmptyPayload);
    }
    let bad = |e: String| SetupError::BadPayload(e);
    let mut archive = zip::ZipArchive::new(Cursor::new(payload)).map_err(|e| bad(e.to_string()))?;
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| bad(e.to_string()))?;
        let name = entry.name().map_err(|e| bad(e.to_string()))?.into_owned();
        if !is_plain(&name) {
            return Err(bad(name));
        }
        let mut data = Vec::new();
        entry
            .read_to_end(&mut data)
            .map_err(|e| bad(e.to_string()))?;
        files.push((name, data));
    }
    if !files.iter().any(|(name, _)| name == PROGRAM) {
        return Err(bad(format!("{PROGRAM} is missing")));
    }
    Ok(files)
}

/// Windows does not let anyone replace or delete a running program.
fn is_in_use(e: &io::Error) -> bool {
    e.kind() == ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)
}

fn is_running(program: &Path) -> bool {
    let open = std::fs::OpenOptions::new().write(true).open(program);
    open.is_err_and(|e| is_in_use(&e))
}

/// Writes beside the old file, then takes its place, so that a power cut
/// never leaves half a program.
fn write(path: &Path, data: &[u8]) -> Result<(), SetupError> {
    if path.ends_with(PROGRAM) && is_running(path) {
        return Err(SetupError::Running);
    }
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    std::fs::write(&new, data)
        .and_then(|()| std::fs::rename(&new, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&new);
            file_error(path)(e)
        })
}

fn shortcut(at: &Path, target: &Path) -> Result<(), SetupError> {
    let script = "$ErrorActionPreference='Stop'; \
        $s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:CB_LINK); \
        $s.TargetPath=$env:CB_TARGET; $s.WorkingDirectory=$env:CB_FOLDER; \
        $s.Description='CutBeam'; $s.Save()";
    let folder = target.parent().unwrap_or(target);
    powershell(
        script,
        &[
            ("CB_LINK", at),
            ("CB_TARGET", target),
            ("CB_FOLDER", folder),
        ],
    )
    .map(drop)
    .map_err(|e| SetupError::Shortcut(e.to_string()))
}

/// Installs, or updates an installed version. `progress` goes from 0 to 1.
pub fn install(
    plan: &Plan,
    system: &System,
    payload: &[u8],
    progress: &mut dyn FnMut(f32),
) -> Result<(), SetupError> {
    check_folder(&plan.folder)?;
    let files = unpack(payload)?;
    progress(0.15);
    std::fs::create_dir_all(&plan.folder).map_err(file_error(&plan.folder))?;
    let program = plan.folder.join(PROGRAM);
    // The program first: when it is running, nothing else has changed yet.
    let (first, others): (Vec<_>, Vec<_>) = files.iter().partition(|(name, _)| name == PROGRAM);
    let steps = files.len() as f32;
    for (index, (name, data)) in first.into_iter().chain(others).enumerate() {
        write(&plan.folder.join(name), data)?;
        progress(0.15 + 0.4 * (index + 1) as f32 / steps);
    }
    let uninstaller = plan.folder.join(UNINSTALLER);
    let own = std::env::current_exe().map_err(file_error(&uninstaller))?;
    if own != uninstaller {
        std::fs::copy(&own, &uninstaller).map_err(file_error(&uninstaller))?;
    }
    progress(0.65);

    let start = system.start_menu.join(SHORTCUT);
    let desktop = system.desktop.join(SHORTCUT);
    let mut shortcuts = vec![start];
    if plan.desktop_shortcut {
        shortcuts.push(desktop);
    }
    // Written before the rest, so that a failure can still be undone.
    let mut names: Vec<String> = files.into_iter().map(|(name, _)| name).collect();
    names.push(UNINSTALLER.into());
    let record = Record {
        version: VERSION.into(),
        files: names,
        shortcuts: shortcuts.clone(),
    };
    let text =
        serde_json::to_vec_pretty(&record).map_err(|e| SetupError::BadPayload(e.to_string()))?;
    write(&plan.folder.join(RECORD), &text)?;
    for path in &shortcuts {
        shortcut(path, &program)?;
        progress(0.85);
    }
    register(plan, system, &program, &uninstaller).map_err(SetupError::Registry)?;
    progress(1.0);
    Ok(())
}

/// Replaces the copy in `folder`, installed or portable, by this version. The
/// program that asked for it is closing: waits for it as long as `patience`.
pub fn update(
    folder: &Path,
    system: &System,
    payload: &[u8],
    patience: Duration,
    progress: &mut dyn FnMut(f32),
) -> Result<(), SetupError> {
    check_folder(folder)?;
    let installed = folder.join(RECORD).exists();
    if !installed && !folder.join(PORTABLE_MARK).exists() {
        return Err(SetupError::NotInstalled);
    }
    let end = Instant::now() + patience;
    while is_running(&folder.join(PROGRAM)) {
        if Instant::now() >= end {
            return Err(SetupError::Running);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if installed {
        // What the user chose the first time, or changed since.
        let taken = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(system.class_key(EXTENSION))
            .and_then(|key| key.get_value::<String, _>(""));
        let plan = Plan {
            folder: folder.to_owned(),
            desktop_shortcut: system.desktop.join(SHORTCUT).exists(),
            open_projects: taken.is_ok_and(|v| v == FILE_TYPE),
        };
        return install(&plan, system, payload, progress);
    }
    let mut files = unpack(payload)?;
    files.sort_by_key(|(name, _)| name != PROGRAM);
    let steps = files.len() as f32;
    for (index, (name, data)) in files.iter().enumerate() {
        write(&folder.join(name), data)?;
        progress((index + 1) as f32 / steps);
    }
    Ok(())
}

fn register(plan: &Plan, system: &System, program: &Path, uninstaller: &Path) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = user.create_subkey(system.uninstall_key())?;
    let shown = |p: &Path| p.display().to_string();
    let size: u64 = std::fs::read_dir(&plan.folder)?
        .filter_map(|e| e.ok()?.metadata().ok())
        .map(|m| m.len())
        .sum();
    key.set_value("DisplayName", &"CutBeam")?;
    key.set_value("DisplayVersion", &VERSION)?;
    key.set_value("Publisher", &"CutBeam contributors")?;
    key.set_value("DisplayIcon", &shown(program))?;
    key.set_value("InstallLocation", &shown(&plan.folder))?;
    let command = format!("\"{}\" --uninstall", uninstaller.display());
    key.set_value("QuietUninstallString", &format!("{command} --silent"))?;
    key.set_value("UninstallString", &command)?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    let kilobytes = u32::try_from(size / 1024).unwrap_or(u32::MAX);
    key.set_value("EstimatedSize", &kilobytes)?;

    if plan.open_projects {
        let (key, _) = user.create_subkey(system.class_key(FILE_TYPE))?;
        key.set_value("", &"CutBeam project")?;
        let (icon, _) = key.create_subkey("DefaultIcon")?;
        icon.set_value("", &format!("\"{}\",0", program.display()))?;
        let (open, _) = key.create_subkey("shell\\open\\command")?;
        open.set_value("", &format!("\"{}\" \"%1\"", program.display()))?;
        let (extension, _) = user.create_subkey(system.class_key(EXTENSION))?;
        extension.set_value("", &FILE_TYPE)?;
    }
    Ok(())
}

/// Missing is as good as deleted.
fn delete(path: &Path) -> Result<(), SetupError> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) if path.ends_with(PROGRAM) && is_in_use(&e) => Err(SetupError::Running),
        other => other.map_err(file_error(path)),
    }
}

/// Removes an installed version. Projects are never touched.
pub fn uninstall(
    folder: &Path,
    system: &System,
    with_settings: bool,
    progress: &mut dyn FnMut(f32),
) -> Result<(), SetupError> {
    check_folder(folder)?;
    let record: Record = std::fs::read(folder.join(RECORD))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .ok_or(SetupError::NotInstalled)?;
    // The program first: when it is running, everything stays in place.
    delete(&folder.join(PROGRAM))?;
    progress(0.3);
    for path in &record.shortcuts {
        // The record is a plain file: only trust it for our own shortcuts.
        if path.ends_with(SHORTCUT) {
            delete(path)?;
        }
    }
    unregister(system).map_err(SetupError::Registry)?;
    progress(0.6);
    let own = std::env::current_exe().unwrap_or_default();
    let running_here = own.parent() == Some(folder);
    for name in record.files.iter().filter(|n| is_plain(n)) {
        let path = folder.join(name);
        if !(running_here && path == own) {
            delete(&path)?;
        }
    }
    delete(&folder.join(RECORD))?;
    if with_settings {
        for name in SETTINGS {
            delete(&system.settings.join(name))?;
        }
        // Stays when the user keeps something there.
        let _ = std::fs::remove_dir(&system.settings);
    }
    progress(0.9);
    if running_here {
        // Windows finishes this once the program has closed.
        self_replace::self_delete_outside_path(folder).map_err(file_error(&own))?;
    }
    // Also stays when it holds files that are not ours.
    let _ = std::fs::remove_dir(folder);
    progress(1.0);
    Ok(())
}

fn unregister(system: &System) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let missing_is_fine = |r: io::Result<()>| match r {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    };
    missing_is_fine(user.delete_subkey_all(system.uninstall_key()))?;
    missing_is_fine(user.delete_subkey_all(system.class_key(FILE_TYPE)))?;
    // Another program may have taken the file type since.
    let extension = system.class_key(EXTENSION);
    if let Ok(key) = user.open_subkey_with_flags(&extension, KEY_READ | KEY_WRITE)
        && key.get_value::<String, _>("").is_ok_and(|v| v == FILE_TYPE)
    {
        missing_is_fine(key.delete_value(""))?;
        let empty = key.enum_keys().next().is_none() && key.enum_values().next().is_none();
        if empty {
            missing_is_fine(user.delete_subkey(&extension))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_are_accepted() {
        for good in ["cutbeam.exe", "LICENSE", "a b.txt"] {
            assert!(is_plain(good), "{good}");
        }
        for bad in ["", "..", ".", "a/b", "a\\b", "C:x", "/x", "../cutbeam.exe"] {
            assert!(!is_plain(bad), "{bad}");
        }
    }

    #[test]
    fn dangerous_folders_are_refused() {
        for bad in ["C:\\", "CutBeam", "", "."] {
            assert!(check_folder(Path::new(bad)).is_err(), "{bad}");
        }
        assert!(check_folder(Path::new("C:\\Tools\\CutBeam")).is_ok());
    }
}
