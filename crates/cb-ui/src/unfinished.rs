//! Remembers the job that is running, to go on with it after a power cut, a
//! pulled cable or a stop.

use crate::actions::Dialog;
use crate::jobs::duration_text;
use crate::settings::Folder;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{call_it, strong_button};
use cb_cam::Program;
use cb_controller::ControllerState;
use cb_core::kurbo::Point;
use cb_mcp::Workspace;
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const PROGRAM_FILE: &str = "unfinished.gcode";
const PROGRESS_FILE: &str = "unfinished.json";
const SAVE_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct Progress {
    /// Lines the machine accepted.
    done: usize,
    /// Numbers of the machine at the zero of the program, and at the last
    /// place known.
    start: Option<[f64; 2]>,
    head: Option<[f64; 2]>,
    seconds: f64,
}

pub struct Unfinished {
    program: Program,
    progress: Progress,
    active: bool,
    since: Instant,
    /// Jobs completed before this one.
    completed: usize,
    saved: Instant,
    /// Writes the program without freezing the window.
    writer: Option<JoinHandle<()>>,
    /// Line where the job stopped, and the one chosen in the window.
    stopped: usize,
    chosen: usize,
    /// Place of the head at the chosen line, found by reading the program.
    place: Option<(usize, Option<Point>)>,
}

impl Unfinished {
    fn new(program: Program, progress: Progress) -> Self {
        let now = Instant::now();
        Self {
            program,
            progress,
            active: false,
            since: now,
            completed: 0,
            saved: now,
            writer: None,
            stopped: 0,
            chosen: 0,
            place: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// The job is over: works out where.
    fn close(&mut self) {
        self.active = false;
        let head = self.progress.head.zip(self.progress.start);
        let head = head.map(|(h, z)| Point::new(h[0] - z[0], h[1] - z[1]));
        self.stopped = self.program.stopped_at(self.progress.done, head);
        self.chosen = self.stopped;
    }

    fn percent(&self, line: usize) -> f64 {
        line as f64 / self.program.len().max(1) as f64 * 100.0
    }

    fn place(&mut self) -> Option<Point> {
        let (line, place) = self
            .place
            .filter(|(line, _)| *line == self.chosen)
            .unwrap_or_else(|| (self.chosen, self.program.position_at(self.chosen)));
        self.place = Some((line, place));
        place
    }

    fn save_progress(&self, folder: &Folder) {
        // Losing it only means that the job cannot be resumed.
        if let Ok(text) = serde_json::to_vec(&self.progress) {
            let _ = cb_io::write_atomically(&folder.file(PROGRESS_FILE), &text);
        }
    }
}

/// Removes the files, once they are written.
fn forget(state: &mut State) {
    let Some(mut job) = state.unfinished.take() else {
        return;
    };
    if let Some(writer) = job.writer.take() {
        let _ = writer.join();
    }
    for name in [PROGRESS_FILE, PROGRAM_FILE] {
        let _ = std::fs::remove_file(state.folder.file(name));
    }
}

/// A job left by the last session.
pub fn load(folder: &Folder) -> Option<Unfinished> {
    let progress = std::fs::read(folder.file(PROGRESS_FILE)).ok()?;
    let progress: Progress = serde_json::from_slice(&progress).ok()?;
    let program = Program::new(&std::fs::read_to_string(folder.file(PROGRAM_FILE)).ok()?);
    if progress.done == 0 || program.is_empty() {
        return None;
    }
    let mut job = Unfinished::new(program, progress);
    job.close();
    Some(job)
}

/// Starts a job and keeps what is needed to resume it. False when the machine
/// refused.
pub fn start(state: &mut State, w: &mut Workspace, gcode: String) -> bool {
    let program = Program::new(&gcode);
    let start = w.program_zero(program.starts_at_head());
    let completed = w.controller.finished_jobs();
    if let Err(e) = w.start_job(&gcode) {
        state.refused(&e);
        return false;
    }
    forget(state);
    let progress = Progress {
        start,
        head: None,
        ..Progress::default()
    };
    let mut job = Unfinished::new(program, progress);
    job.active = true;
    job.completed = completed;
    let path = state.folder.file(PROGRAM_FILE);
    job.writer = Some(std::thread::spawn(move || {
        let _ = cb_io::write_atomically(&path, gcode.as_bytes());
    }));
    job.save_progress(&state.folder);
    state.unfinished = Some(job);
    true
}

/// Follows the running job. Called on every frame.
pub fn follow(state: &mut State, w: &Workspace) {
    let Some(job) = state.unfinished.as_mut().filter(|j| j.active) else {
        return;
    };
    if w.controller.finished_jobs() > job.completed {
        return forget(state);
    }
    let running = w.controller.state().is_busy();
    job.progress.done = job.progress.done.max(w.controller.progress().done);
    job.progress.seconds = job.since.elapsed().as_secs_f64();
    if running && let Some(position) = w.controller.position() {
        // Not after a stop: a board that restarted says it is at zero.
        job.progress.head = Some(position);
    }
    if !running {
        job.close();
    }
    if !running || job.saved.elapsed() > SAVE_EVERY {
        job.saved = Instant::now();
        job.save_progress(&state.folder);
    }
    if running {
        return;
    }
    if job.progress.done == 0 {
        return forget(state);
    }
    let text = state.t(
        "Travail interrompu. Vous pouvez le reprendre dans l'onglet Laser.",
        "The job was interrupted. You can resume it in the Laser tab.",
    );
    state.toast(Tone::Bad, text);
}

/// Part of the laser panel, when a job waits to be resumed.
pub fn banner(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let Some(job) = state.unfinished.as_ref().filter(|j| !j.active) else {
        return;
    };
    let text = lang.t("Travail interrompu à", "Job interrupted at");
    let text = format!("{text} {:.0} %", job.percent(job.stopped));
    ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
    ui.horizontal(|ui| {
        if ui
            .button(lang.t("Reprendre le travail…", "Resume the job…"))
            .clicked()
        {
            state.dialogs.open(Dialog::Resume);
        }
        if ui.button(lang.t("Oublier", "Forget")).clicked() {
            forget(state);
        }
    });
    ui.separator();
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let Some(job) = state.unfinished.as_mut().filter(|j| !j.active) else {
        return state.dialogs.close(Dialog::Resume);
    };
    ui.set_width(420.0);
    let text = lang.t("Temps déjà passé :", "Time already spent:");
    ui.label(format!("{text} {}", duration_text(job.progress.seconds)));
    let last = job.program.len().saturating_sub(1);
    let name = lang.t("Reprendre à la ligne", "Resume at line");
    ui.horizontal(|ui| {
        ui.label(name);
        ui.spacing_mut().slider_width = 170.0;
        call_it(&ui.add(egui::Slider::new(&mut job.chosen, 0..=last)), name);
    });
    let show = |v: f64| format!("{:.*}", unit.decimals(), unit.show(v));
    let place = job.place().map_or_else(String::new, |p| {
        format!("   X {}   Y {} {}", show(p.x), show(p.y), unit.name())
    });
    ui.label(format!("{:.1} %{place}", job.percent(job.chosen)));
    let hint = lang.t(
        "CutBeam propose l'endroit où la tête s'est arrêtée. Reculez un peu s'il manque un trait.",
        "CutBeam suggests the place where the head stopped. Go back a little if a line is missing.",
    );
    ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
    ui.separator();
    let relative = job.program.starts_at_head();
    let place = if relative {
        lang.t(
            "2. Remettez la tête exactement au point de départ du travail.",
            "2. Put the head back exactly where the job started.",
        )
    } else {
        lang.t(
            "2. Si la machine a été éteinte ou heurtée, CutBeam vous demandera de nouveau où est la tête.",
            "2. If the machine was switched off or bumped, CutBeam will ask again where the head is.",
        )
    };
    for step in [
        lang.t(
            "1. Ne bougez pas la pièce.",
            "1. Do not move the workpiece.",
        ),
        place,
        lang.t(
            "3. Lunettes, ventilation, extincteur à portée.",
            "3. Goggles, ventilation, extinguisher at hand.",
        ),
    ] {
        ui.add(egui::Label::new(step).wrap());
    }
    let ready = *w.controller.state() == ControllerState::Idle;
    if let (true, Some(a), Some(b)) = (relative, job.progress.start, w.controller.position()) {
        let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
        let label = lang.t(
            "Ramener la tête au point de départ",
            "Take the head back to the start",
        );
        let hint = lang.t(
            "Seulement si la machine est restée allumée",
            "Only if the machine stayed on",
        );
        let away = dx.hypot(dy) > 0.01;
        let button = ui.add_enabled(ready && away, egui::Button::new(label));
        if button.on_hover_text(hint).clicked() {
            let speed = state
                .settings
                .jog_speed_mm_min
                .min(w.settings.max_speed_mm_min);
            if let Err(e) = w.controller.jog_by(dx, dy, speed) {
                state.problem(&e);
            }
        }
    }
    ui.add_space(6.0);
    let mut go = false;
    ui.horizontal(|ui| {
        let label = lang.t("Reprendre maintenant", "Resume now");
        go = strong_button(ui, ready, label).clicked();
        if !ready {
            ui.weak(lang.t("Machine non prête", "Machine not ready"));
        }
    });
    if !go {
        return;
    }
    let job = state.unfinished.as_ref();
    match job.and_then(|j| j.program.from_line(j.chosen)) {
        Some(gcode) => {
            state.dialogs.close(Dialog::Resume);
            if start(state, w, gcode) {
                crate::history::go_on(state, w);
            }
        }
        None => {
            let text = lang.t(
                "Il ne reste rien à graver après cette ligne.",
                "Nothing is left to burn after this line.",
            );
            state.toast(Tone::Bad, text);
        }
    }
}
