//! Builds the files people download, in `dist`:
//!
//! - `CutBeam-x.y.z-setup.exe`
//! - `CutBeam-x.y.z-portable.zip`
//! - `SHA256SUMS.txt`
//!
//! Run it on Windows with `cargo run -p cb-deploy --bin package`.

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TARGET: &str = "x86_64-pc-windows-msvc";

const PORTABLE_NOTE: &str = "\
Version portable de CutBeam. Gardez ce fichier à côté de cutbeam.exe : vos
réglages iront dans le dossier data, au même endroit. Sans lui, CutBeam utilise
le dossier de réglages de Windows.

Portable version of CutBeam. Keep this file next to cutbeam.exe: your settings
go in the data folder, in the same place. Without it, CutBeam uses the settings
folder of Windows.
";

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .context("workspace folder")?
        .to_owned();
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist)?;

    cargo(&root, &["build", "--release", "-p", "cb-ui"], None)?;
    let release = root.join("target/release");
    let mut files = vec![
        ("cutbeam.exe", std::fs::read(release.join("cutbeam.exe"))?),
        ("README.md", std::fs::read(root.join("README.md"))?),
        ("LICENSE", std::fs::read(root.join("LICENSE"))?),
        ("LICENSE-MIT", std::fs::read(root.join("LICENSE-MIT"))?),
        (
            "LICENSE-APACHE",
            std::fs::read(root.join("LICENSE-APACHE"))?,
        ),
        ("THIRD-PARTY-LICENSES.txt", notices(&root)?.into_bytes()),
    ];
    check_alone(&files[0].1)?;
    let payload = root.join("target/payload.zip");
    std::fs::write(&payload, archive("", &files)?)?;
    let build = [
        "build",
        "--release",
        "-p",
        "cb-deploy",
        "--bin",
        "cutbeam-setup",
    ];
    cargo(&root, &build, Some(&payload))?;

    check_alone(&std::fs::read(release.join("cutbeam-setup.exe"))?)?;
    let setup = dist.join(format!("CutBeam-{VERSION}-setup.exe"));
    std::fs::copy(release.join("cutbeam-setup.exe"), &setup)?;
    let portable = dist.join(format!("CutBeam-{VERSION}-portable.zip"));
    files.push(("portable.txt", PORTABLE_NOTE.into()));
    std::fs::write(&portable, archive("CutBeam/", &files)?)?;

    let mut sums = String::new();
    for path in [&setup, &portable] {
        let data = std::fs::read(path)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        for byte in Sha256::digest(&data) {
            write!(sums, "{byte:02x}")?;
        }
        writeln!(sums, "  {name}")?;
        println!("{name}  {:.1} MB", data.len() as f64 / 1e6);
    }
    std::fs::write(dist.join("SHA256SUMS.txt"), sums)?;
    Ok(())
}

/// A fresh Windows lacks the C runtime: the programs must carry their own.
fn check_alone(program: &[u8]) -> Result<()> {
    let name = b"vcruntime140";
    let needs = program
        .windows(name.len())
        .any(|w| w.eq_ignore_ascii_case(name));
    ensure!(!needs, "the C runtime is missing: see .cargo/config.toml");
    Ok(())
}

fn cargo(root: &Path, arguments: &[&str], payload: Option<&Path>) -> Result<()> {
    let mut command = Command::new("cargo");
    command.current_dir(root).args(arguments);
    if let Some(path) = payload {
        command.env("CUTBEAM_PAYLOAD", path);
    }
    ensure!(command.status()?.success(), "cargo {arguments:?} failed");
    Ok(())
}

fn archive(folder: &str, files: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(9));
    for (name, data) in files {
        archive.start_file(format!("{folder}{name}"), options)?;
        archive.write_all(data)?;
    }
    Ok(archive.finish()?.into_inner())
}

/// Licenses of the libraries built into the program, with their texts.
fn notices(root: &Path) -> Result<String> {
    let output = Command::new("cargo")
        .current_dir(root)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--filter-platform",
            TARGET,
        ])
        .output()?;
    ensure!(output.status.success(), "cargo metadata failed");
    let data: Value = serde_json::from_slice(&output.stdout)?;
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let packages: HashMap<String, Value> = list(&data["packages"])
        .into_iter()
        .map(|p| (text(&p["id"]), p))
        .collect();
    let nodes: HashMap<String, Value> = list(&data["resolve"]["nodes"])
        .into_iter()
        .map(|n| (text(&n["id"]), n))
        .collect();
    // Follow what ends up in the program, not the tools and the tests.
    let own = |p: &Value| p["source"].is_null();
    let mut waiting: Vec<String> = packages
        .values()
        .filter(|p| own(p) && matches!(p["name"].as_str(), Some("cb-ui" | "cb-deploy")))
        .map(|p| text(&p["id"]))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(id) = waiting.pop() {
        let Some(node) = nodes.get(&id).filter(|_| seen.insert(id.clone())) else {
            continue;
        };
        for dep in list(&node["deps"]) {
            if list(&dep["dep_kinds"]).iter().any(|k| k["kind"].is_null()) {
                waiting.push(text(&dep["pkg"]));
            }
        }
    }
    let mut used: Vec<&Value> = seen.iter().filter_map(|id| packages.get(id)).collect();
    used.retain(|p| !own(p));
    used.sort_by_key(|p| (text(&p["name"]), text(&p["version"])));

    let mut out = String::from("Libraries used by CutBeam, and their licenses.\n\n");
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for package in used {
        let name = format!("{} {}", text(&package["name"]), text(&package["version"]));
        let license = package["license"].as_str().unwrap_or("see its text below");
        let source = format!("https://crates.io/crates/{}", text(&package["name"]));
        writeln!(out, "{name}: {license}\n    {source}")?;
        let folder = PathBuf::from(text(&package["manifest_path"]));
        for file in license_files(folder.parent().unwrap_or(&folder)) {
            let words = String::from_utf8_lossy(&std::fs::read(file)?).replace("\r\n", "\n");
            texts
                .entry(words.trim().to_owned())
                .or_default()
                .push(name.clone());
        }
    }
    for (words, names) in texts {
        let line = "-".repeat(78);
        write!(out, "\n{line}\n{}\n{line}\n\n{words}\n", names.join(", "))?;
    }
    Ok(out)
}

fn license_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let name = name.to_uppercase();
            p.is_file()
                && [
                    "LICENSE",
                    "LICENCE",
                    "COPYING",
                    "NOTICE",
                    "UNLICENSE",
                    "OFL",
                ]
                .iter()
                .any(|start| name.starts_with(start))
        })
        .collect();
    files.sort();
    files
}
