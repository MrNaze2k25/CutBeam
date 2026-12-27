//! Jobs done, to look back at their settings or to make one again, and the
//! hours of the laser, to remember to clean its lens.

use crate::actions::Dialog;
use crate::i18n::Lang;
use crate::jobs::duration_text;
use crate::settings::Folder;
use crate::state::{AfterSave, State, Tone};
use crate::theme;
use crate::widgets::{Number, number};
use cb_core::{CutLayer, CutMode, Project};
use cb_mcp::Workspace;
use eframe::egui::{self, RichText, ScrollArea, Stroke, Ui};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;

const FILE: &str = "history.json";
const PROJECTS: &str = "history";
const MAX_JOBS: usize = 60;
/// Room that the copies of the projects may take.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Running,
    Done,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Also the name of its project, in the folder of the history.
    pub id: String,
    pub date: String,
    pub time: String,
    pub name: String,
    pub seconds: f64,
    pub machine: String,
    pub material: Option<String>,
    /// Layers burnt, with their settings.
    pub layers: Vec<CutLayer>,
    pub end: End,
    #[serde(default)]
    pub simulated: bool,
    #[serde(default)]
    pub touch_up: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    jobs: Vec<Entry>,
    /// Seconds of work of the real machine.
    seconds: f64,
    cleaned_at: f64,
    clean_every_h: f64,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            jobs: Vec::new(),
            seconds: 0.0,
            cleaned_at: 0.0,
            clean_every_h: 10.0,
        }
    }
}

struct Current {
    id: String,
    since: Instant,
    completed: usize,
}

pub struct History {
    folder: PathBuf,
    stored: Stored,
    current: Option<Current>,
}

impl History {
    pub fn load(folder: &Folder) -> Self {
        let mut stored: Stored = std::fs::read(folder.file(FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        for job in &mut stored.jobs {
            // CutBeam was closed during the job.
            if job.end == End::Running {
                job.end = End::Stopped;
            }
        }
        for v in [&mut stored.seconds, &mut stored.cleaned_at] {
            if !(v.is_finite() && *v >= 0.0) {
                *v = 0.0;
            }
        }
        if !(1.0..=1000.0).contains(&stored.clean_every_h) {
            stored.clean_every_h = 10.0;
        }
        Self {
            folder: folder.path().to_owned(),
            stored,
            current: None,
        }
    }

    pub fn jobs(&self) -> &[Entry] {
        &self.stored.jobs
    }

    fn save(&self) {
        // Losing the history must not stop the work.
        if let Ok(text) = serde_json::to_vec_pretty(&self.stored) {
            let _ = cb_io::write_atomically(&self.folder.join(FILE), &text);
        }
    }

    fn project(&self, id: &str) -> PathBuf {
        self.folder.join(PROJECTS).join(format!("{id}.cutbeam"))
    }

    /// True for a copy kept here, which must not be overwritten by a save.
    pub fn owns(&self, path: &Path) -> bool {
        path.parent() == Some(&self.folder.join(PROJECTS))
    }

    fn hours_since_cleaning(&self) -> f64 {
        (self.stored.seconds - self.stored.cleaned_at).max(0.0) / 3600.0
    }

    fn needs_cleaning(&self) -> bool {
        self.hours_since_cleaning() >= self.stored.clean_every_h
    }

    fn cleaned(&mut self) {
        self.stored.cleaned_at = self.stored.seconds;
        self.save();
    }

    fn remove(&mut self, id: &str) {
        self.stored.jobs.retain(|j| j.id != id);
        // Already gone is fine.
        let _ = std::fs::remove_file(self.project(id));
    }

    /// Drops the oldest jobs when there are too many, or too large ones.
    fn trim(&mut self) {
        let mut room = MAX_BYTES;
        let mut old = Vec::new();
        for (index, job) in self.stored.jobs.iter().enumerate() {
            let size = std::fs::metadata(self.project(&job.id)).map_or(0, |m| m.len());
            // The last job is always kept.
            if index > 0 && (index >= MAX_JOBS || size > room) {
                old.push(job.id.clone());
            }
            room = room.saturating_sub(size);
        }
        for id in old {
            self.remove(&id);
        }
    }

    fn end(&mut self, id: &str, seconds: f64, end: End) {
        let Some(job) = self.stored.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        job.end = end;
        job.seconds += seconds;
        if !job.simulated {
            self.stored.seconds += seconds;
        }
        self.save();
    }
}

/// Layers of the page that the laser burns.
fn burnt_layers(project: &Project) -> Vec<CutLayer> {
    let used = |l: &&CutLayer| {
        l.is_burned()
            && project
                .shapes()
                .iter()
                .flat_map(|s| s.leaves())
                .any(|leaf| leaf.shape.layer == l.id)
    };
    project.layers.iter().filter(used).cloned().collect()
}

/// Notes the job that has just started.
pub fn begin(state: &mut State, w: &Workspace, name: Option<&str>) {
    let (date, time) = crate::clock::date_and_time();
    let mut id = crate::clock::file_stamp();
    while state.history.stored.jobs.iter().any(|j| j.id == id) {
        id.push('b');
    }
    let file = w.path.as_ref().and_then(|p| p.file_stem());
    let file = file.map(|n| n.to_string_lossy().into_owned());
    let untitled = state.t("Sans titre", "Untitled").to_owned();
    let entry = Entry {
        id: id.clone(),
        date,
        time,
        name: name.map(str::to_owned).or(file).unwrap_or(untitled),
        seconds: 0.0,
        machine: w.profile().map(|p| p.name()).unwrap_or_default(),
        material: state.settings.material.clone(),
        layers: burnt_layers(&w.project),
        end: End::Running,
        simulated: w.controller.is_simulated(),
        touch_up: state.job.brush.is_on(),
    };
    let history = &mut state.history;
    history.stored.jobs.insert(0, entry);
    let folder = history.folder.join(PROJECTS);
    let _ = std::fs::create_dir_all(&folder);
    let path = history.project(&id);
    let project = w.project.clone();
    std::thread::spawn(move || {
        // Without its copy, the job is only listed.
        let _ = cb_io::save_project_to_file(&project, &path);
    });
    history.current = Some(Current {
        id,
        since: Instant::now(),
        completed: w.controller.finished_jobs(),
    });
    history.trim();
    history.save();
}

/// The last job goes on after a stop: its time adds up.
pub fn go_on(state: &mut State, w: &Workspace) {
    let history = &mut state.history;
    if let Some(job) = history.stored.jobs.first_mut() {
        job.end = End::Running;
        history.current = Some(Current {
            id: job.id.clone(),
            since: Instant::now(),
            completed: w.controller.finished_jobs(),
        });
    }
}

/// Sees when the job ends. Called on every frame.
pub fn follow(state: &mut State, w: &Workspace) {
    let running = state.unfinished.as_ref().is_some_and(|j| j.is_active());
    let history = &mut state.history;
    if running {
        return;
    }
    if let Some(job) = history.current.take() {
        let end = if w.controller.finished_jobs() > job.completed {
            End::Done
        } else {
            End::Stopped
        };
        history.end(&job.id, job.since.elapsed().as_secs_f64(), end);
    }
}

/// Reminder in the laser panel.
pub fn banner(ui: &mut Ui, state: &mut State) {
    if !state.history.needs_cleaning() {
        return;
    }
    let lang = state.lang();
    let hours = state.history.hours_since_cleaning();
    egui::Frame::new()
        .stroke(Stroke::new(1.0, theme::AMBER))
        .corner_radius(theme::ROUNDING)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let text = match lang {
                Lang::Fr => format!("Nettoyez la lentille : {hours:.0} h de laser."),
                Lang::En => format!("Clean the lens: {hours:.0} h of laser."),
            };
            ui.label(RichText::new(text).color(theme::AMBER).strong());
            let text = lang.t(
                "Machine débranchée, coton-tige et alcool isopropylique, sans appuyer.",
                "Machine unplugged, cotton swab and isopropyl alcohol, without pressing.",
            );
            ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
            if ui.button(lang.t("C'est fait", "Done")).clicked() {
                state.history.cleaned();
            }
        });
    ui.add_space(4.0);
}

fn layer_text(l: &CutLayer, lang: Lang) -> String {
    let mode = match l.mode {
        CutMode::Line => lang.t("ligne", "line"),
        CutMode::Fill => lang.t("remplissage", "fill"),
        CutMode::OffsetFill => lang.t("anneaux", "rings"),
        CutMode::Image => "image",
    };
    format!(
        "{} {mode}, {:.0} mm/min, {:.0} %, × {}",
        l.id, l.speed_mm_per_min, l.max_power_pct, l.passes
    )
}

pub fn window(ui: &mut Ui, state: &mut State, _w: &mut Workspace) {
    let lang = state.lang();
    ui.set_width(520.0);
    ui.horizontal(|ui| {
        let hours = state.history.hours_since_cleaning();
        ui.label(match lang {
            Lang::Fr => format!("Lentille : {hours:.1} h depuis le dernier nettoyage."),
            Lang::En => format!("Lens: {hours:.1} h since it was last cleaned."),
        });
        if ui.button(lang.t("Nettoyée", "Cleaned")).clicked() {
            state.history.cleaned();
        }
    });
    ui.horizontal(|ui| {
        let name = lang.t("Me le rappeler toutes les", "Remind me every");
        ui.label(name);
        let look = Number {
            range: 1.0..=1000.0,
            speed: 0.5,
            decimals: 0,
            suffix: " h",
        };
        if number(ui, &mut state.history.stored.clean_every_h, look, name) {
            state.history.save();
        }
    });
    ui.separator();
    if state.history.jobs().is_empty() {
        let text = lang.t(
            "Vos travaux apparaîtront ici, avec leurs réglages.",
            "Your jobs will show here, with their settings.",
        );
        ui.weak(text);
        return;
    }
    let (mut again, mut remove) = (None, None);
    let height = (ui.ctx().content_rect().height() - 260.0).clamp(160.0, 420.0);
    ScrollArea::vertical().max_height(height).show(ui, |ui| {
        for job in state.history.jobs() {
            ui.push_id(&job.id, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(&job.name);
                    ui.weak(format!("{} {}", job.date, job.time));
                    let (color, text) = match job.end {
                        End::Done => (theme::GREEN, lang.t("terminé", "done")),
                        End::Stopped => (theme::AMBER, lang.t("arrêté", "stopped")),
                        End::Running => (theme::CYAN_BRIGHT, lang.t("en cours", "running")),
                    };
                    ui.colored_label(color, text);
                });
                let mut facts = vec![duration_text(job.seconds)];
                if job.simulated {
                    facts.push(lang.t("simulation", "simulation").to_owned());
                } else if !job.machine.is_empty() {
                    facts.push(job.machine.clone());
                }
                if job.touch_up {
                    facts.push(lang.t("retouche", "touch-up").to_owned());
                }
                ui.weak(facts.join(", "));
                for layer in &job.layers {
                    ui.label(layer_text(layer, lang));
                }
                ui.horizontal(|ui| {
                    let there = state.history.project(&job.id).exists();
                    let button = egui::Button::new(lang.t("Refaire", "Make again"));
                    let hint = lang.t(
                        "Ouvre une copie du dessin, avec ses réglages",
                        "Opens a copy of the drawing, with its settings",
                    );
                    if ui.add_enabled(there, button).on_hover_text(hint).clicked() {
                        again = Some(state.history.project(&job.id));
                    }
                    let button = egui::Button::new(lang.t("Supprimer", "Delete"));
                    if ui.add_enabled(job.end != End::Running, button).clicked() {
                        remove = Some(job.id.clone());
                    }
                });
            });
            ui.separator();
        }
    });
    if let Some(id) = remove {
        state.history.remove(&id);
        state.history.save();
    }
    if let Some(path) = again {
        state.dialogs.close(Dialog::History);
        // Asks first when the open project has changes.
        state.open_next = Some(AfterSave::Open(Some(path)));
    }
}

/// Says that the project on screen is a copy.
pub fn opened(state: &mut State) {
    let text = state.t(
        "Copie du travail ouverte. Vérifiez la pièce et l'origine, puis Démarrer.",
        "Copy of the job opened. Check the part and the origin, then Start.",
    );
    state.toast(Tone::Good, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, simulated: bool) -> Entry {
        Entry {
            id: id.into(),
            date: String::new(),
            time: String::new(),
            name: "a".into(),
            seconds: 0.0,
            machine: String::new(),
            material: None,
            layers: vec![],
            end: End::Running,
            simulated,
            touch_up: false,
        }
    }

    #[test]
    fn hours_add_up_and_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("cutbeam-history-{}", std::process::id()));
        let folder = Folder::at(&dir);
        let mut history = History::load(&folder);
        history.stored.jobs = vec![entry("b", true), entry("a", false)];
        history.end("a", 9.5 * 3600.0, End::Done);
        history.end("b", 50.0 * 3600.0, End::Done);
        assert!(!history.needs_cleaning(), "a simulation does not count");
        history.end("a", 3600.0, End::Stopped);
        assert!(history.needs_cleaning());
        let mut again = History::load(&folder);
        assert!(again.needs_cleaning());
        assert_eq!(again.jobs()[1].end, End::Stopped);
        again.cleaned();
        assert!(!History::load(&folder).needs_cleaning());
        for i in 0..80 {
            again.stored.jobs.insert(0, entry(&i.to_string(), true));
        }
        again.trim();
        assert_eq!(
            (again.jobs().len(), again.jobs()[0].id.as_str()),
            (MAX_JOBS, "79")
        );
        std::fs::write(folder.file(FILE), "{broken").unwrap();
        assert!(History::load(&folder).jobs().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
