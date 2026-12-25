//! Publishes a new version: everyone who has CutBeam is then offered the
//! update. Started by `publier.bat`, which asks its questions in French.
//!
//! It checks the tools, sets the version number, runs the tests, builds the
//! downloads, and only then asks before sending anything. With `essai` it
//! stops there and sends nothing.

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::io::{IsTerminal, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

type Version = (u32, u32, u32);

struct Tool {
    root: PathBuf,
    gh: PathBuf,
}

fn main() {
    if let Err(problem) = run() {
        eprintln!("\nARRÊT : {problem:#}");
        eprintln!("Rien n'a été proposé aux utilisateurs. Corrigez, puis relancez publier.bat.");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let trial = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("essai") => true,
        Some(other) => bail!("option inconnue : {other} (seule « essai » existe)"),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .context("dossier du projet")?
        .to_owned();
    println!("\n2/4 Vérification…");
    let gh = if trial {
        PathBuf::from("gh")
    } else {
        github_tool()?
    };
    let tool = Tool { root, gh };

    if !trial && tool.read("git", &["config", "user.email"]).is_err() {
        // Git refuses to save without a name. Public, so nothing personal.
        tool.run("git", &["config", "user.name", "CutBeam contributors"])?;
        let address = "contributors@cutbeam.invalid";
        tool.run("git", &["config", "user.email", address])?;
    }
    let manifest = tool.root.join("Cargo.toml");
    let before = std::fs::read_to_string(&manifest)?;
    let current = version_in(&before)?;
    let (page, published) = if trial {
        ("https://github.com/essai/cutbeam".to_owned(), None)
    } else {
        (tool.project_page()?, tool.last_release()?)
    };

    println!("\nPage du projet    : {page}");
    println!(
        "Dernière version  : {}",
        published.map_or("aucune".to_owned(), show)
    );
    let version = choose_version(current, published)?;
    let notes = ask("Quoi de neuf ? (une ligne, Entrée pour passer) : ")?;
    let changes = tool.read("git", &["status", "--short"])?;
    if !changes.is_empty() {
        println!("\nFichiers modifiés, qui feront partie de cette version :\n{changes}");
    }

    std::fs::write(&manifest, with_version(&before, version)?)?;
    let built = tool.build(&page, version);
    if trial {
        std::fs::write(&manifest, &before)?;
        // Puts the version back in Cargo.lock too.
        tool.read("cargo", &["metadata", "--format-version", "1"])?;
        built?;
        println!("\nEssai réussi. Rien n'a été envoyé, le numéro de version est inchangé.");
        return Ok(());
    }
    let files = built?;

    let name = show(version);
    println!("\nTout est prêt. Seront publics : le code du projet et la version {name}.");
    if !yes(&format!("Publier CutBeam {name} maintenant ? (o/n) : "))? {
        println!("Rien n'a été envoyé. Relancez publier.bat quand vous voulez.");
        return Ok(());
    }
    tool.send(&name, &notes, &files)?;
    println!("\nCutBeam {name} est publié : {page}/releases/latest");
    println!("Le bouton « Mettre à jour » apparaît au prochain démarrage de chaque CutBeam.");
    Ok(())
}

/// GitHub's own command line tool, installed and signed in.
fn github_tool() -> Result<PathBuf> {
    let find = || {
        // A fresh installation is not yet in the PATH of this console.
        let usual = std::env::var_os("ProgramFiles")
            .map(|dir| PathBuf::from(dir).join("GitHub CLI").join("gh.exe"));
        [Some(PathBuf::from("gh")), usual]
            .into_iter()
            .flatten()
            .find(|gh| Command::new(gh).arg("--version").output().is_ok())
    };
    let gh = match find() {
        Some(gh) => gh,
        None => {
            println!("Il manque GitHub CLI, l'outil officiel de GitHub (gratuit).");
            ensure!(
                yes("L'installer maintenant ? (o/n) : ")?,
                "GitHub CLI est nécessaire : https://cli.github.com"
            );
            let install = ["install", "--id", "GitHub.cli", "--exact"];
            let _ = Command::new("winget").args(install).status();
            find().context("GitHub CLI n'a pas été installé : https://cli.github.com")?
        }
    };
    let signed_in = || {
        Command::new(&gh)
            .args(["auth", "status", "--hostname", "github.com"])
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !signed_in() {
        println!("\nConnexion à GitHub : suivez les étapes, le navigateur va s'ouvrir.");
        let login = ["auth", "login", "--hostname", "github.com"];
        let _ = Command::new(&gh)
            .args(login)
            // Without this right, GitHub refuses the file of the automatic tests.
            .args(["--scopes", "workflow"])
            .args(["--git-protocol", "https", "--web"])
            .status();
        ensure!(signed_in(), "la connexion à GitHub n'a pas abouti");
    }
    // Lets git push with the same account.
    let _ = Command::new(&gh).args(["auth", "setup-git"]).status();
    Ok(gh)
}

impl Tool {
    fn run(&self, program: impl AsRef<Path>, arguments: &[&str]) -> Result<()> {
        let program = program.as_ref();
        let status = Command::new(program)
            .current_dir(&self.root)
            .args(arguments)
            .status()
            .with_context(|| program.display().to_string())?;
        ensure!(
            status.success(),
            "{} {} a échoué",
            program.display(),
            arguments.join(" ")
        );
        Ok(())
    }

    fn read(&self, program: impl AsRef<Path>, arguments: &[&str]) -> Result<String> {
        let program = program.as_ref();
        let output = Command::new(program)
            .current_dir(&self.root)
            .args(arguments)
            .output()
            .with_context(|| program.display().to_string())?;
        ensure!(
            output.status.success(),
            "{} {} : {}",
            program.display(),
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8(output.stdout)?.trim_end().to_owned())
    }

    /// Address of the GitHub project, created the first time.
    fn project_page(&self) -> Result<String> {
        if self.read("git", &["remote", "get-url", "origin"]).is_err() {
            println!("\nPremière publication : le projet n'est pas encore sur GitHub.");
            println!("Il doit être PUBLIC, sinon personne ne peut télécharger les mises à jour.");
            let name = ask("Nom du projet sur GitHub (Entrée : cutbeam) : ")?;
            let name = if name.is_empty() { "cutbeam" } else { &name };
            ensure!(
                yes(&format!(
                    "Créer le projet public « {name} » sur votre compte ? (o/n) : "
                ))?,
                "aucun projet GitHub"
            );
            let create = ["repo", "create", name, "--public", "--source", "."];
            self.run(&self.gh, &[&create[..], &["--remote", "origin"]].concat())?;
        }
        let text = self.read(&self.gh, &["repo", "view", "--json", "url,visibility"])?;
        let info: Value = serde_json::from_str(&text)?;
        let url = info["url"].as_str().unwrap_or_default();
        ensure!(
            url.starts_with("https://github.com/"),
            "adresse inattendue : {url}"
        );
        ensure!(
            info["visibility"] == "PUBLIC",
            "{url} est privé : personne ne pourrait télécharger les mises à jour. \
             Rendez-le public dans ses réglages GitHub"
        );
        Ok(url.to_owned())
    }

    fn last_release(&self) -> Result<Option<Version>> {
        let list = ["release", "list", "--limit", "50", "--exclude-drafts"];
        let text = self.read(&self.gh, &[&list[..], &["--json", "tagName"]].concat())?;
        let list: Vec<Value> = serde_json::from_str(&text)?;
        Ok(list
            .iter()
            .filter_map(|r| parse(r["tagName"].as_str()?.strip_prefix('v')?))
            .max())
    }

    /// Tests, then the files to download.
    fn build(&self, page: &str, version: Version) -> Result<Vec<PathBuf>> {
        println!("\n3/4 Tests, plusieurs minutes. Laissez cette fenêtre ouverte…");
        // Built first, because the quiet tests show nothing meanwhile.
        self.run("cargo", &["test", "--workspace", "--no-run"])?;
        self.run("cargo", &["test", "--workspace", "--quiet"])?;
        println!("\n4/4 Fabrication des fichiers, environ 5 minutes…");
        let status = Command::new("cargo")
            .current_dir(&self.root)
            .args(["run", "--release", "-p", "cb-deploy", "--bin", "package"])
            // Tells the program where its updates are.
            .env("CUTBEAM_REPOSITORY", page)
            .status()?;
        ensure!(status.success(), "la fabrication a échoué");
        let dist = self.root.join("dist");
        let name = show(version);
        let files = [
            format!("CutBeam-{name}-setup.exe"),
            format!("CutBeam-{name}-portable.zip"),
            "SHA256SUMS.txt".to_owned(),
        ]
        .map(|file| dist.join(file));
        for file in &files {
            ensure!(file.exists(), "il manque {}", file.display());
        }
        Ok(files.into())
    }

    fn send(&self, name: &str, notes: &str, files: &[PathBuf]) -> Result<()> {
        self.run("git", &["add", "--all"])?;
        if !self.read("git", &["status", "--short"])?.is_empty() {
            let message = format!("Release {name}\n\n{notes}");
            self.run("git", &["commit", "--quiet", "-m", message.trim()])?;
        }
        self.run("git", &["push", "--set-upstream", "origin", "HEAD"])?;
        let commit = self.read("git", &["rev-parse", "HEAD"])?;
        let notes = if notes.is_empty() {
            format!("CutBeam {name}")
        } else {
            notes.to_owned()
        };
        // GitHub makes the version visible once every file has arrived.
        let (tag, title) = (format!("v{name}"), format!("CutBeam {name}"));
        let files: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        let mut arguments = vec!["release", "create", &tag];
        arguments.extend(files.iter().map(String::as_str));
        arguments.extend(["--target", &commit, "--title", &title]);
        arguments.extend(["--notes", &notes, "--latest"]);
        self.run(&self.gh, &arguments)
    }
}

fn parse(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|p| p.parse::<u32>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn show((a, b, c): Version) -> String {
    format!("{a}.{b}.{c}")
}

/// The only line of the main manifest that starts with `version = `.
fn version_line(manifest: &str) -> Result<&str> {
    manifest
        .lines()
        .find(|line| line.starts_with("version = \""))
        .context("numéro de version introuvable dans Cargo.toml")
}

fn version_in(manifest: &str) -> Result<Version> {
    let line = version_line(manifest)?;
    let text = line.split('"').nth(1).unwrap_or_default();
    parse(text).with_context(|| format!("numéro de version illisible : {text}"))
}

fn with_version(manifest: &str, version: Version) -> Result<String> {
    let line = version_line(manifest)?;
    Ok(manifest.replacen(line, &format!("version = \"{}\"", show(version)), 1))
}

fn choose_version(current: Version, published: Option<Version>) -> Result<Version> {
    // A version that was built but never sent is proposed again.
    let next = match published {
        Some((a, b, c)) if current <= (a, b, c) => (a, b, c + 1),
        _ => current,
    };
    loop {
        let question = format!("Nouvelle version (Entrée : {}) : ", show(next));
        let answer = ask(&question)?;
        let version = if answer.is_empty() {
            Some(next)
        } else {
            parse(&answer)
        };
        match version {
            None => println!("Trois nombres, par exemple 0.2.0."),
            Some(v) if published.is_some_and(|p| v <= p) => {
                println!("Il faut un numéro plus grand que la version publiée.");
            }
            Some(v) => return Ok(v),
        }
    }
}

fn ask(question: &str) -> Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    let count = std::io::stdin().read_line(&mut line)?;
    ensure!(count > 0, "plus de réponse à lire");
    if !std::io::stdin().is_terminal() {
        println!("{}", line.trim());
    }
    Ok(line.trim().to_owned())
}

fn yes(question: &str) -> Result<bool> {
    let answer = ask(question)?.to_lowercase();
    Ok(matches!(answer.as_str(), "o" | "oui" | "y" | "yes"))
}
