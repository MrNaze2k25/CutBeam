//! Finds a newer version on the project page, downloads its installer and
//! hands over to it. The installer waits for CutBeam to close, replaces it and
//! opens it again.

use crate::i18n::{Explain, Lang};
use cb_controller::online::web_agent;
use sha2::{Digest, Sha256};
use std::fmt::{self, Write as _};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

/// Published with every version. Its file names carry the version number, so
/// this one small file says what is new and how to check it.
const LIST: &str = "SHA256SUMS.txt";
const MAX_LIST_BYTES: u64 = 64 * 1024;
const MAX_SETUP_BYTES: u64 = 400 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|p| {
            // `parse` would also take "+1".
            let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse::<u32>().ok()).flatten()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub sha256: String,
}

impl Release {
    fn file(&self) -> String {
        format!("CutBeam-{}-setup.exe", self.version)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("no version has been published yet")]
    NothingPublished,
    #[error("the update could not be downloaded: {0}")]
    Download(String),
    #[error("the downloaded file is damaged")]
    Damaged,
    #[error("the update could not be written: {0}")]
    File(#[from] std::io::Error),
}

impl Explain for UpdateError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (Lang::En, other) => other.to_string(),
            (Lang::Fr, Self::NothingPublished) => "Aucune version publiée pour l'instant.".into(),
            (Lang::Fr, Self::Download(e)) => format!("Téléchargement impossible : {e}"),
            (Lang::Fr, Self::Damaged) => {
                "Le fichier téléchargé est abîmé. CutBeam n'a pas été modifié.".into()
            }
            (Lang::Fr, Self::File(e)) => format!("Impossible d'enregistrer la mise à jour : {e}"),
        }
    }
}

/// Reads the installer line of a `SHA256SUMS.txt`.
fn parse_list(text: &str) -> Option<Release> {
    text.lines().find_map(|line| {
        let (sha256, name) = line.split_once("  ")?;
        let name = name.trim().strip_prefix("CutBeam-")?;
        let version = Version::parse(name.strip_suffix("-setup.exe")?)?;
        let good = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
        good.then(|| Release {
            version,
            sha256: sha256.to_ascii_lowercase(),
        })
    })
}

fn get(
    url: &str,
    limit: u64,
    minutes: u64,
) -> Result<(impl Read + use<>, Option<u64>), UpdateError> {
    // The address is fixed when the program is built. Only a test build can
    // point to this computer, where there is no certificate.
    let local = url.starts_with("http://127.0.0.1:");
    let agent = web_agent(Duration::from_secs(minutes * 60), !local);
    let response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => UpdateError::NothingPublished,
        other => UpdateError::Download(other.to_string()),
    })?;
    let body = response.into_body();
    let size = body.content_length();
    Ok((body.into_with_config().limit(limit).reader(), size))
}

/// The newest published version, whether or not it is newer than this one.
pub fn latest(repository: &str) -> Result<Release, UpdateError> {
    let url = format!("{repository}/releases/latest/download/{LIST}");
    let (mut reader, _) = get(&url, MAX_LIST_BYTES, 1)?;
    let mut text = String::new();
    reader
        .read_to_string(&mut text)
        .map_err(|e| UpdateError::Download(e.to_string()))?;
    parse_list(&text).ok_or(UpdateError::NothingPublished)
}

/// Downloads the installer in `folder` and checks it. `progress` goes from 0
/// to 1.
pub fn download(
    repository: &str,
    release: &Release,
    folder: &Path,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, UpdateError> {
    let file = release.file();
    let url = format!("{repository}/releases/download/v{}/{file}", release.version);
    let (mut reader, size) = get(&url, MAX_SETUP_BYTES, 60)?;
    std::fs::create_dir_all(folder)?;
    let path = folder.join(file);
    let mut out = std::fs::File::create(&path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut done = 0_u64;
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|e| UpdateError::Download(e.to_string()))?;
        if count == 0 {
            break;
        }
        let data = &buffer[..count];
        hash.update(data);
        out.write_all(data)?;
        done += count as u64;
        if let Some(size) = size.filter(|s| *s > 0) {
            progress((done as f32 / size as f32).min(1.0));
        }
    }
    // Closed before anyone runs it.
    drop(out);
    let mut found = String::new();
    for byte in hash.finalize() {
        let _ = write!(found, "{byte:02x}");
    }
    if found != release.sha256 {
        let _ = std::fs::remove_file(&path);
        return Err(UpdateError::Damaged);
    }
    Ok(path)
}

/// Folder of the downloaded installer.
pub fn download_folder() -> PathBuf {
    std::env::temp_dir().join("CutBeam-update")
}

/// Removes the installer of the last update.
pub fn clean() {
    // It may still be closing; the next start removes it.
    let _ = std::fs::remove_dir_all(download_folder());
}

/// Folder of this program, when the installer knows how to update it: it was
/// installed, or it is the portable version.
fn updatable_folder() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.to_owned();
    ["installed.json", crate::settings::PORTABLE_MARK]
        .iter()
        .any(|mark| folder.join(mark).exists())
        .then_some(folder)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Stage {
    #[default]
    Nothing,
    Checking,
    Available(Release),
    Downloading(Release, f32),
    /// The installer waits in this file.
    Ready(Release, PathBuf),
}

enum News {
    Latest(Result<Release, UpdateError>),
    Progress(f32),
    Downloaded(Result<PathBuf, UpdateError>),
}

/// What the interface must do after some news.
#[derive(Debug)]
pub enum Event {
    /// Only told when the user asked.
    UpToDate,
    Problem(UpdateError),
    /// The user clicked, and everything is there: restart.
    Ready,
}

pub struct Updater {
    /// Address of the project page. Empty in a build nobody publishes.
    repository: String,
    folder: PathBuf,
    current: Option<Version>,
    pub stage: Stage,
    news: Option<Receiver<News>>,
    asked: bool,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new(
            crate::settings::REPOSITORY,
            env!("CARGO_PKG_VERSION"),
            download_folder(),
        )
    }
}

impl Updater {
    pub fn new(repository: &str, current: &str, folder: PathBuf) -> Self {
        Self {
            repository: repository.trim_end_matches('/').to_owned(),
            folder,
            current: Version::parse(current),
            stage: Stage::Nothing,
            news: None,
            asked: false,
        }
    }

    pub fn set_repository(&mut self, repository: &str) {
        self.repository = repository.to_owned();
    }

    pub fn has_address(&self) -> bool {
        !self.repository.is_empty()
    }

    fn spawn(
        &mut self,
        ctx: &eframe::egui::Context,
        work: impl FnOnce(&mut dyn FnMut(News)) + Send + 'static,
    ) {
        let (sender, receiver): (Sender<News>, _) = channel();
        self.news = Some(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            work(&mut |news| {
                // The window may be gone by then.
                let _ = sender.send(news);
                ctx.request_repaint();
            });
        });
    }

    /// `asked` by the user: say something even when there is nothing new.
    pub fn check(&mut self, ctx: &eframe::egui::Context, asked: bool) {
        if self.has_address() && self.stage == Stage::Nothing {
            self.asked = asked;
            self.stage = Stage::Checking;
            let repository = self.repository.clone();
            self.spawn(ctx, move |tell| tell(News::Latest(latest(&repository))));
        } else if self.stage == Stage::Checking {
            self.asked |= asked;
        }
    }

    /// Starts the download of the version that was found.
    pub fn fetch(&mut self, ctx: &eframe::egui::Context) {
        if let Stage::Available(release) = self.stage.clone() {
            self.stage = Stage::Downloading(release.clone(), 0.0);
            let (repository, folder) = (self.repository.clone(), self.folder.clone());
            self.spawn(ctx, move |tell| {
                let mut shown = 0.0;
                let result = download(&repository, &release, &folder, &mut |p| {
                    // One message per percent is enough.
                    if p - shown >= 0.01 {
                        shown = p;
                        tell(News::Progress(p));
                    }
                });
                tell(News::Downloaded(result));
            });
        }
    }

    pub fn poll(&mut self) -> Option<Event> {
        loop {
            let news = match self.news.as_ref()?.try_recv() {
                Ok(news) => news,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.news = None;
                    return None;
                }
            };
            match (news, std::mem::take(&mut self.stage)) {
                (News::Progress(p), Stage::Downloading(release, _)) => {
                    self.stage = Stage::Downloading(release, p);
                }
                (News::Downloaded(Ok(path)), Stage::Downloading(release, _)) => {
                    self.stage = Stage::Ready(release, path);
                    return Some(Event::Ready);
                }
                (News::Downloaded(Err(e)), Stage::Downloading(release, _)) => {
                    self.stage = Stage::Available(release);
                    return Some(Event::Problem(e));
                }
                (News::Latest(Ok(release)), _) if Some(release.version) > self.current => {
                    self.stage = Stage::Available(release);
                }
                (News::Latest(Ok(_)), _) => return self.asked.then_some(Event::UpToDate),
                // No network at the start is not worth a message.
                (News::Latest(Err(e)), _) => return self.asked.then_some(Event::Problem(e)),
                (_, stage) => self.stage = stage,
            }
        }
    }

    /// Page to open by hand, when this copy cannot be replaced: one built from
    /// the sources, or another system.
    pub fn page(&self) -> Option<String> {
        updatable_folder()
            .is_none()
            .then(|| format!("{}/releases/latest", self.repository))
    }

    /// Starts the installer. CutBeam must close right after.
    pub fn hand_over(&mut self, project: Option<&Path>, lang: Lang) -> Result<(), UpdateError> {
        let Stage::Ready(release, setup) = self.stage.clone() else {
            return Err(UpdateError::Damaged);
        };
        let folder = updatable_folder().ok_or(UpdateError::Damaged)?;
        let mut command = std::process::Command::new(setup);
        command.arg("--update").arg("--dir").arg(folder);
        command.args(["--lang", lang.t("fr", "en")]);
        if let Some(project) = project {
            command.arg("--open").arg(project);
        }
        match command.spawn() {
            Ok(_) => Ok(()),
            Err(e) => {
                // The file may have been removed since: download it again.
                self.stage = Stage::Available(release);
                Err(e.into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::time::Instant;

    fn sum(data: &[u8]) -> String {
        Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Serves fixed answers, and nothing else, on this computer.
    fn site(pages: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let path = first.split(' ').nth(1).unwrap();
                let page = pages.iter().find(|(p, _)| *p == path);
                let (status, data) = page.map_or(("404 Not Found", &[][..]), |p| ("200 OK", &p.1));
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(data).unwrap();
            }
        });
        format!("http://{address}/me/cutbeam")
    }

    const LIST_PAGE: &str = "/me/cutbeam/releases/latest/download/SHA256SUMS.txt";
    const SETUP_PAGE: &str = "/me/cutbeam/releases/download/v0.2.0/CutBeam-0.2.0-setup.exe";

    fn list(data: &[u8]) -> Vec<u8> {
        let zip = "0".repeat(64);
        format!(
            "{zip}  CutBeam-0.2.0-portable.zip\n{}  CutBeam-0.2.0-setup.exe\n",
            sum(data)
        )
        .into_bytes()
    }

    fn updater(site: &str, current: &str, name: &str) -> Updater {
        let folder = std::env::temp_dir().join(format!("cutbeam-up-{name}-{}", std::process::id()));
        Updater::new(site, current, folder)
    }

    fn wait(updater: &mut Updater, done: impl Fn(&Stage) -> bool) -> Option<Event> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let event = updater.poll();
            if event.is_some() || done(&updater.stage) {
                return event;
            }
            assert!(Instant::now() < end, "timeout at {:?}", updater.stage);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        let v = |t| Version::parse(t).unwrap();
        assert!(v("0.10.0") > v("0.9.9") && v("1.0.0") > v("0.99.99"));
        for bad in [
            "", "1", "1.2", "1.2.3.4", "1.2.x", "+1.2.3", "1..3", "v1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_proper_list_is_accepted() {
        let sha = "a".repeat(64);
        let good = parse_list(&format!("{sha}  CutBeam-1.2.3-setup.exe\r\n")).unwrap();
        assert_eq!(good.version, Version(1, 2, 3));
        for bad in [
            String::new(),
            "<html>".into(),
            format!("{sha}  CutBeam-1.2.3-portable.zip"),
            format!("{sha}  CutBeam-../../x-setup.exe"),
            format!("{sha}  Other-1.2.3-setup.exe"),
            "abc  CutBeam-1.2.3-setup.exe".into(),
        ] {
            assert_eq!(parse_list(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_newer_version_is_found_and_downloaded() {
        let setup: Vec<u8> = (0..300_000_u32).map(|i| i as u8).collect();
        let site = site(vec![(LIST_PAGE, list(&setup)), (SETUP_PAGE, setup.clone())]);
        let ctx = eframe::egui::Context::default();
        let mut updater = updater(&site, "0.1.0", "good");
        updater.check(&ctx, false);
        assert!(wait(&mut updater, |s| matches!(s, Stage::Available(_))).is_none());
        updater.fetch(&ctx);
        let event = wait(&mut updater, |_| false);
        assert!(matches!(event, Some(Event::Ready)), "{event:?}");
        let Stage::Ready(release, path) = &updater.stage else {
            panic!("{:?}", updater.stage);
        };
        assert_eq!(release.version.to_string(), "0.2.0");
        assert_eq!(std::fs::read(path).unwrap(), setup);
        std::fs::remove_dir_all(&updater.folder).unwrap();
    }

    #[test]
    fn a_changed_file_is_refused() {
        let site = site(vec![
            (LIST_PAGE, list(b"the real one")),
            (SETUP_PAGE, b"another one".to_vec()),
        ]);
        let ctx = eframe::egui::Context::default();
        let mut updater = updater(&site, "0.1.0", "bad");
        updater.check(&ctx, false);
        wait(&mut updater, |s| matches!(s, Stage::Available(_)));
        updater.fetch(&ctx);
        let event = wait(&mut updater, |_| false);
        assert!(matches!(event, Some(Event::Problem(UpdateError::Damaged))));
        // Offered again, and nothing is left on the disk.
        assert!(matches!(updater.stage, Stage::Available(_)));
        assert_eq!(std::fs::read_dir(&updater.folder).unwrap().count(), 0);
        std::fs::remove_dir_all(&updater.folder).unwrap();
    }

    #[test]
    fn nothing_new_is_only_said_when_asked() {
        let ctx = eframe::egui::Context::default();
        let same = site(vec![(LIST_PAGE, list(b"x"))]);
        let empty = site(vec![]);
        for current in ["0.2.0", "0.3.0"] {
            let mut updater = updater(&same, current, "same");
            updater.check(&ctx, false);
            assert!(wait(&mut updater, |s| *s == Stage::Nothing).is_none());
            updater.check(&ctx, true);
            let event = wait(&mut updater, |_| false);
            assert!(matches!(event, Some(Event::UpToDate)), "{event:?}");
        }
        let mut updater = updater(&empty, "0.1.0", "empty");
        updater.check(&ctx, true);
        let event = wait(&mut updater, |_| false);
        assert!(matches!(
            event,
            Some(Event::Problem(UpdateError::NothingPublished))
        ));
    }

    /// GitHub answers with redirections: `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn files_of_a_real_release_arrive() {
        let page = "https://github.com/jqlang/jq/releases/latest/download";
        let (mut reader, _) = get(&format!("{page}/sha256sum.txt"), MAX_LIST_BYTES, 1).unwrap();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert!(text.contains("jq-"), "{text}");
        let missing = get(&format!("{page}/{LIST}"), MAX_LIST_BYTES, 1);
        assert!(matches!(missing, Err(UpdateError::NothingPublished)));
    }

    #[test]
    fn a_build_without_address_never_looks() {
        let mut updater = updater("", "0.1.0", "none");
        updater.check(&eframe::egui::Context::default(), true);
        assert_eq!(updater.stage, Stage::Nothing);
    }
}
