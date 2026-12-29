//! The window: layout, files, background work and closing.

use crate::actions::{self, Action, Dialog};
use crate::clock::date_and_time;
use crate::jobs::Purpose;
use crate::panels::{Panel, Viewer, default_layout};
use crate::settings::{AppSettings, Folder};
use crate::state::{AfterSave, State, Tone};
use crate::update::{Event, Stage};
use crate::{bars, canvas, dialogs, estimate, making, preview, theme, unfinished};
use cb_controller::{Catalog, ControllerState};
use cb_core::{Command, NewShape, Project, ShapeKind, VariableData};
use cb_io::{ImportKind, import_file};
use cb_mcp::{SharedWorkspace, Workspace};
use eframe::egui::{self, Frame, Margin, Panel as Side, RichText, vec2};
use egui_dock::{DockArea, DockState};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const BACKUP_FILE: &str = "backup.cutbeam";
pub const CATALOG_FILE: &str = "machines_online.json";

pub struct App {
    pub shared: SharedWorkspace,
    pub state: State,
    dock: DockState<Panel>,
    last_backup: Instant,
    backed_up_revision: u64,
    saved_settings: AppSettings,
    /// Look last applied: contrast, text size.
    look: Option<(bool, f32)>,
    finished_jobs: usize,
}

fn new_project(w: &mut Workspace, settings: &AppSettings) {
    w.replace_project(Project::default(), None);
    if let Some(id) = &settings.machine
        && let Some(profile) = w.catalog.get(id)
    {
        w.project.bed = profile.bed();
        w.project.machine = Some(id.clone());
    }
    let (date, time) = date_and_time();
    w.project.variables = VariableData {
        date,
        time,
        ..VariableData::default()
    };
}

/// Built-in machines, with the online list downloaded earlier on top.
pub fn load_catalog(folder: &Folder) -> Catalog {
    let mut catalog = Catalog::built_in();
    let online = std::fs::read_to_string(folder.file(CATALOG_FILE))
        .ok()
        .and_then(|text| Catalog::from_json(&text).ok());
    // A newer CutBeam may know better than an old download.
    if let Some(online) = online.filter(|o| o.updated >= catalog.updated) {
        catalog.merge(online);
    }
    catalog
}

impl App {
    pub fn new(ctx: &egui::Context, folder: Folder, file: Option<&Path>) -> Self {
        let settings = AppSettings::load(&folder);
        let mut w = Workspace::new(
            Project::default(),
            settings.job.clone(),
            load_catalog(&folder),
        );
        new_project(&mut w, &settings);
        let shared = SharedWorkspace::new(w);
        let state = State::new(settings.clone(), folder, &shared, ctx);
        let mut app = Self {
            shared,
            state,
            dock: default_layout(),
            last_backup: Instant::now(),
            backed_up_revision: 0,
            saved_settings: settings,
            look: None,
            finished_jobs: 0,
        };
        if app.state.settings.check_updates {
            app.state.updater.check(ctx, false);
        }
        if !app.state.folder.file("settings.json").exists() {
            // Keeps the MCP token made for the first start.
            if let Err(e) = app.state.settings.save(&app.state.folder) {
                app.state.toast(Tone::Bad, e);
            }
        }
        app.state.unfinished = unfinished::load(&app.state.folder);
        match file {
            Some(path) => app.open_path(path),
            None => app.look_for_backup(),
        }
        app
    }

    fn look_for_backup(&mut self) {
        let path = self.state.folder.file(BACKUP_FILE);
        if let Ok(project) = cb_io::load_project_from_file(&path)
            && project.pages.iter().any(|p| !p.shapes.is_empty())
        {
            self.state.dialogs.recovery = Some(Box::new(project));
        }
    }

    pub fn open_path(&mut self, path: &Path) {
        let mut w = self.shared.lock();
        match cb_io::load_project_from_file(path) {
            Ok(project) => {
                let copy = self.state.history.owns(path);
                w.replace_project(project, (!copy).then(|| path.to_owned()));
                if copy {
                    crate::history::opened(&mut self.state);
                }
                // The settings follow the machine of the project.
                if let Some(profile) = w.profile().cloned() {
                    w.settings.use_profile(&profile);
                }
                self.state.selection.clear();
                self.state.job.brush.clear();
                self.state.zoom_to_fit = true;
            }
            Err(e) => self.state.problem(&e),
        }
    }

    /// A single photo is looked at right away, to offer its settings.
    pub fn import_all(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.import_path(path);
        }
        if let [path] = paths
            && ImportKind::from_path(path) == Some(ImportKind::Picture)
            && !self.state.selection.is_empty()
        {
            self.state.ask(Action::Show(Dialog::Photo));
        }
    }

    pub fn import_path(&mut self, path: &Path) {
        if path.extension().is_some_and(|e| e == "cutbeam") {
            return self.guarded(AfterSave::Open(Some(path.to_owned())));
        }
        let dpi = self.state.settings.picture_dpi;
        let mut imported = match import_file(path, dpi) {
            Ok(imported) => imported,
            Err(e) => return self.state.problem(&e),
        };
        for shape in &mut imported.shapes {
            if let ShapeKind::Image(image) = &mut shape.kind {
                image.dither = self.state.settings.dither;
            }
        }
        let mut w = self.shared.lock();
        let bed = w.project.bed.rect();
        for shape in &mut imported.shapes {
            // Photos of a phone are much larger than the bed.
            if let ShapeKind::Image(image) = &mut shape.kind {
                let room =
                    (bed.width() * 0.9 / image.width_mm).min(bed.height() * 0.9 / image.height_mm);
                if room < 1.0 {
                    image.width_mm *= room;
                    image.height_mm *= room;
                }
            }
        }
        let Some(bounds) = imported.bounds() else {
            return;
        };
        // Pictures are centered; drawings keep their place when it is on the bed.
        let inside = bounds.x0 >= -0.01
            && bounds.y0 >= -0.01
            && bounds.x1 <= bed.x1 + 0.01
            && bounds.y1 <= bed.y1 + 0.01;
        if !inside || ImportKind::from_path(path) == Some(ImportKind::Picture) {
            let shift = bed.center() - bounds.center();
            imported.translate(shift.x, shift.y);
        }
        if let Some(tint) = imported.tint.take()
            && let [
                NewShape {
                    kind: ShapeKind::Image(image),
                    ..
                },
            ] = &imported.shapes[..]
        {
            self.state.colors.remember(image, tint);
        }
        let large = bounds.width() > bed.width() + 0.01 || bounds.height() > bed.height() + 0.01;
        let skipped = imported.skipped.clone();
        self.state.run_and_select(&mut w, imported.into_command());
        if !skipped.is_empty() {
            let list: Vec<String> = skipped.iter().map(|(k, n)| format!("{k} ({n})")).collect();
            let text = self.state.t("Éléments ignorés :", "Left out:");
            let text = format!("{text} {}", list.join(", "));
            self.state.toast(Tone::Bad, text);
        }
        if large {
            let text = self.state.t(
                "Dessin plus grand que le plateau. « En morceaux » le découpe en plusieurs pages.",
                "The drawing is larger than the bed. “In parts” cuts it into several pages.",
            );
            self.state.toast(Tone::Good, text);
        }
    }

    /// Goes on at once, or asks first when something would be lost.
    fn guarded(&mut self, after: AfterSave) {
        let w = self.shared.lock();
        let busy = after == AfterSave::Quit && w.controller.state().is_busy();
        let ask = w.is_modified() || busy;
        drop(w);
        self.state.after_save = Some(after);
        if !ask {
            self.state.resume_after_save();
        }
    }

    /// What was waiting for the project to be saved or given up.
    fn finish_waiting(&mut self, ctx: &egui::Context) {
        let Some(after) = self.state.go_on.take() else {
            return;
        };
        match after {
            AfterSave::New => {
                new_project(&mut self.shared.lock(), &self.state.settings);
                self.state.selection.clear();
                self.state.job.brush.clear();
                self.state.zoom_to_fit = true;
            }
            AfterSave::Open(Some(path)) => self.open_path(&path),
            AfterSave::Open(None) => {
                let dialog = self
                    .file_dialog()
                    .add_filter("CutBeam", &[cb_io::project_file::EXTENSION]);
                if let Some(path) = dialog.pick_file() {
                    self.open_path(&path);
                }
            }
            AfterSave::Quit => {
                self.state.may_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            AfterSave::Update => {
                let project = self.shared.lock().path.clone();
                let lang = self.state.lang();
                match self.state.updater.hand_over(project.as_deref(), lang) {
                    Ok(()) => {
                        self.state.may_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(e) => self.state.problem(&e),
                }
            }
        }
    }

    /// One click goes all the way: download, then restart.
    fn update(&mut self, ctx: &egui::Context) {
        let updater = &mut self.state.updater;
        if !updater.has_address() {
            let text = self.state.t(
                "Cette copie de CutBeam n'a pas d'adresse de mise à jour.",
                "This copy of CutBeam has no update address.",
            );
            return self.state.toast(Tone::Bad, text);
        }
        match updater.stage {
            Stage::Nothing => updater.check(ctx, true),
            Stage::Checking => updater.check(ctx, true),
            Stage::Downloading(..) => {}
            Stage::Available(_) => match updater.page() {
                Some(page) => ctx.open_url(egui::OpenUrl::new_tab(page)),
                None => updater.fetch(ctx),
            },
            Stage::Ready(..) => self.restart_updated(),
        }
    }

    fn restart_updated(&mut self) {
        if self.shared.lock().controller.state().is_busy() {
            let text = self.state.t(
                "La mise à jour est prête. Attendez la fin du travail, puis cliquez sur Redémarrer et mettre à jour.",
                "The update is ready. Wait for the end of the job, then click Restart and update.",
            );
            return self.state.toast(Tone::Good, text);
        }
        // Another question is on screen: the button stays there for later.
        if self.state.after_save.is_none() && self.state.dialogs.ready.is_none() {
            self.guarded(AfterSave::Update);
        }
    }

    fn follow_update(&mut self) {
        match self.state.updater.poll() {
            None => {}
            Some(Event::Ready) => self.restart_updated(),
            Some(Event::UpToDate) => {
                let text = self.state.t("CutBeam est à jour", "CutBeam is up to date");
                self.state.toast(Tone::Good, text);
            }
            Some(Event::Problem(e)) => self.state.problem(&e),
        }
    }

    fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new();
        match &self.state.settings.projects_dir {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        }
    }

    fn save_dialog(&self, extension: &str) -> Option<PathBuf> {
        let known = self.shared.lock().path.clone();
        let name = known
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.state.t("projet", "project").to_owned());
        let path = self
            .file_dialog()
            .add_filter(extension.to_uppercase(), &[extension])
            .set_file_name(format!("{name}.{extension}"))
            .save_file()?;
        Some(if path.extension().is_none() {
            path.with_extension(extension)
        } else {
            path
        })
    }

    fn save(&mut self, ask: bool) {
        let known = self.shared.lock().path.clone().filter(|_| !ask);
        let path = known.or_else(|| self.save_dialog(cb_io::project_file::EXTENSION));
        let Some(path) = path else {
            // Giving up the file name also gives up what was waiting for it.
            self.state.after_save = None;
            return;
        };
        let result = self.shared.lock().save_to(path);
        match result {
            Ok(()) => {
                let text = self.state.t("Projet enregistré", "Project saved");
                self.state.toast(Tone::Good, text);
                self.drop_backup();
                if self.state.after_save.is_some() {
                    self.state.resume_after_save();
                }
            }
            Err(e) => {
                self.state.after_save = None;
                self.state.problem(&e);
            }
        }
    }

    fn write_export(&mut self, extension: &str, text: &str) {
        let Some(path) = self.save_dialog(extension) else {
            return;
        };
        match cb_io::write_atomically(&path, text.as_bytes()) {
            Ok(()) => {
                let done = self.state.t("Fichier enregistré", "File saved");
                self.state.toast(Tone::Good, done);
            }
            Err(e) => self.state.problem(&e),
        }
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::New => self.guarded(AfterSave::New),
            Action::Open => self.guarded(AfterSave::Open(None)),
            Action::Save => self.save(false),
            Action::SaveAs => self.save(true),
            Action::Quit => self.guarded(AfterSave::Quit),
            Action::Update => self.update(ctx),
            Action::Import => {
                let files = self
                    .file_dialog()
                    .add_filter(
                        "SVG, DXF, PDF, AI, PNG, JPG, BMP, WebP, HEIC",
                        &ImportKind::EXTENSIONS,
                    )
                    .pick_files();
                self.import_all(&files.unwrap_or_default());
            }
            Action::ExportSvg => {
                let text = cb_io::svg::export(&self.shared.lock().project);
                match text {
                    Ok(text) => self.write_export("svg", &text),
                    Err(e) => self.state.problem(&e),
                }
            }
            Action::ExportDxf => {
                let text = cb_io::dxf::export(&self.shared.lock().project);
                self.write_export("dxf", &text);
            }
            Action::ExportGcode => {
                bars::compute(&mut self.state, &self.shared.lock(), Purpose::Export);
            }
            other => self.state.perform(&mut self.shared.lock(), ctx, other),
        }
    }

    fn load_csv(&mut self) {
        let dialog = self.file_dialog().add_filter("CSV", &["csv", "txt"]);
        let Some(path) = dialog.pick_file() else {
            return;
        };
        let text = match std::fs::read(&path) {
            Ok(data) => String::from_utf8_lossy(&data).into_owned(),
            Err(e) => return self.state.toast(Tone::Bad, e.to_string()),
        };
        let mut w = self.shared.lock();
        let variables = VariableData {
            csv: parse_csv(&text),
            csv_row: 0,
            ..w.project.variables.clone()
        };
        self.state.run(&mut w, Command::SetVariables { variables });
    }

    /// Everything that happens between two frames.
    fn work(&mut self, ctx: &egui::Context) {
        self.shared.lock().controller.update();
        self.state.dialogs.close_with_escape(ctx);
        if self.state.dialogs.capturing.is_none() {
            let drawing = !self.state.dialogs.is_open(Dialog::Tune);
            for action in actions::pressed(ctx, &self.state.settings.shortcuts) {
                // Keys must not change a drawing that is out of sight.
                if drawing || action.works_everywhere() {
                    self.state.ask(action);
                }
            }
        }
        for action in std::mem::take(&mut self.state.queue) {
            self.act(ctx, action);
        }
        self.finish_waiting(ctx);
        self.open_waiting_dialogs(ctx);
        self.receive_job();
        self.follow_machine();
        self.follow_update();
        dialogs::receive_catalog(&mut self.state, &mut self.shared.lock());
        self.state.drop_old_toasts();
        if !ctx.input(|i| i.pointer.any_down()) {
            self.state.gesture += 1;
        }
        self.backup();
    }

    /// File choices asked by the panels, and files dropped on the window.
    fn open_waiting_dialogs(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let dropped: Vec<PathBuf> = dropped.iter().map(|f| f.path().to_owned()).collect();
        self.import_all(&dropped);
        if std::mem::take(&mut self.state.dialogs.read.wants_file)
            && let Some(path) = self
                .file_dialog()
                .add_filter("JPG, PNG, BMP, WebP, HEIC", &ImportKind::PICTURES)
                .pick_file()
        {
            crate::test_photo::load(ctx, &mut self.state, path);
        }
        if std::mem::take(&mut self.state.dialogs.series.wants_folder)
            && let Some(folder) = self.file_dialog().pick_folder()
        {
            self.state.dialogs.series.folder = folder;
        }
        if let Some(next) = self.state.open_next.take() {
            self.guarded(next);
        }
        if std::mem::take(&mut self.state.dialogs.wants_csv) {
            self.load_csv();
        }
        if std::mem::take(&mut self.state.pick_projects_dir)
            && let Some(dir) = self.file_dialog().pick_folder()
        {
            self.state.settings.projects_dir = Some(dir);
        }
        if let Some(gcode) = self.state.job.export.take() {
            self.write_export("gcode", &gcode);
        }
    }

    fn receive_job(&mut self) {
        let Some((purpose, answer)) = self.state.job.poll() else {
            return;
        };
        match (purpose, answer) {
            (Purpose::Preview, answer) => {
                let lang = self.state.lang();
                self.state.preview.receive(answer, lang);
            }
            (Purpose::Start, Ok(job)) => self.state.dialogs.ready = Some(job),
            (Purpose::Export, Ok(job)) => self.state.job.export = Some(job.gcode),
            (_, Err(e)) => self.state.problem(&e),
        }
    }

    fn follow_machine(&mut self) {
        let mut w = self.shared.lock();
        unfinished::follow(&mut self.state, &w);
        crate::history::follow(&mut self.state, &w);
        making::receive_nesting(&mut self.state, &mut w);
        crate::models::receive(&mut self.state, &mut w);
        crate::stock::receive(&mut self.state, &mut w);
        crate::splitting::receive(&mut self.state, &mut w);
        let finished = w.controller.finished_jobs();
        if finished != self.finished_jobs {
            self.finished_jobs = finished;
            let text = self.state.t("Travail terminé", "Job finished");
            self.state.toast(Tone::Good, text);
        }
        // Right after a connection: propose the settings of the machine.
        if self.state.dialogs.assistant.greet && w.controller.state().is_connected() {
            self.state.dialogs.assistant.greet = false;
            self.state.dialogs.open(Dialog::MachineAssistant);
        }
    }

    fn backup(&mut self) {
        let minutes = self.state.settings.autosave_minutes;
        let due = Duration::from_secs(u64::from(minutes) * 60);
        if minutes == 0 || self.last_backup.elapsed() < due {
            return;
        }
        self.last_backup = Instant::now();
        let w = self.shared.lock();
        if !w.is_modified() || self.backed_up_revision == w.registry.revision() {
            return;
        }
        self.backed_up_revision = w.registry.revision();
        let project = w.project.clone();
        drop(w);
        let path = self.state.folder.file(BACKUP_FILE);
        if let Err(e) = cb_io::save_project_to_file(&project, &path) {
            self.state.problem(&e);
        }
    }

    fn drop_backup(&self) {
        // Missing is fine: there was nothing to back up.
        let _ = std::fs::remove_file(self.state.folder.file(BACKUP_FILE));
    }

    fn save_settings(&mut self) {
        self.state.settings.job = self.shared.lock().settings.clone();
        if self.state.settings != self.saved_settings {
            self.saved_settings = self.state.settings.clone();
            if let Err(e) = self.state.settings.save(&self.state.folder) {
                self.state.toast(Tone::Bad, e);
            }
        }
    }

    fn window_title(&self, ctx: &egui::Context) {
        let w = self.shared.lock();
        let name = w
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.state.t("Sans titre", "Untitled").to_owned());
        let mark = if w.is_modified() { "*" } else { "" };
        let title = format!("{name}{mark} – CutBeam");
        let id = egui::Id::unique("window-title");
        let shown = ctx.data(|d| d.get_temp::<String>(id));
        if shown.as_ref() != Some(&title) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            ctx.data_mut(|d| d.insert_temp(id, title));
        }
    }

    fn schedule_repaint(&self, ctx: &egui::Context) {
        let w = self.shared.lock();
        let fps = f64::from(self.state.settings.max_fps.max(1));
        let wait = if self.state.preview.is_playing() {
            Duration::from_secs_f64(1.0 / fps)
        } else if self.state.job.is_busy() || w.controller.state().is_busy() {
            Duration::from_millis(50)
        } else if *w.controller.state() != ControllerState::Disconnected {
            Duration::from_millis(200)
        } else if !self.state.toasts.is_empty() {
            Duration::from_millis(500)
        } else {
            // Backups still need a tick now and then.
            Duration::from_secs(20)
        };
        ctx.request_repaint_after(wait);
    }

    fn layout(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut w = self.shared.lock();
        let w = &mut *w;
        let state = &mut self.state;
        state.clean_selection(w);
        state.scene.update(&w.project);
        estimate::refresh(&ctx, state, w);
        let bar = Frame::new()
            .fill(theme::PANEL)
            .inner_margin(Margin::symmetric(8, 4));
        Side::top("menu")
            .frame(bar)
            .show(ui, |ui| bars::menu(ui, state, w));
        Side::bottom("status")
            .frame(bar)
            .show(ui, |ui| bars::status(ui, state, w));
        drawing(ui, state, w, &mut self.dock);
        if let Some(layer) = state.copy_layer.take()
            && state.run(w, Command::UpdateLayer { layer }).is_some()
        {
            let text = state.t("Réglages copiés", "Settings copied");
            state.toast(Tone::Good, text);
        }
        preview::show(&ctx, state, w);
        dialogs::show(&ctx, state, w);
        toasts(&ctx, state);
    }
}

/// The bed, its tools, and the tabs at the right.
fn drawing(ui: &mut egui::Ui, state: &mut State, w: &mut Workspace, dock: &mut DockState<Panel>) {
    let bar = Frame::new()
        .fill(theme::PANEL)
        .inner_margin(Margin::symmetric(8, 4));
    Side::top("toolbar")
        .frame(bar)
        .show(ui, |ui| bars::toolbar(ui, state, w));
    if bars::wants_text(state, w) {
        Side::top("text-toolbar")
            .frame(bar)
            .show(ui, |ui| bars::text_toolbar(ui, state, w));
    }
    Side::bottom("palette")
        .frame(bar)
        .show(ui, |ui| bars::palette(ui, state, w));
    let narrow = Frame::new()
        .fill(theme::PANEL)
        .inner_margin(Margin::symmetric(4, 6));
    Side::left("tools")
        .resizable(false)
        .exact_size(bars::tools_width(ui.available_height()))
        .frame(narrow)
        .show(ui, |ui| bars::tools(ui, state));
    if std::mem::take(&mut state.reset_panels) {
        *dock = default_layout();
    }
    if let Some(place) = state.show_panel.take().and_then(|p| dock.find_tab(&p)) {
        // Refused only for a tab that is not there any more.
        let _ = dock.set_active_tab(place);
    }
    Side::right("panels")
        .resizable(true)
        .default_size(355.0)
        .size_range(330.0..=620.0)
        .frame(Frame::new().fill(theme::PANEL))
        .show(ui, |ui| {
            let style = theme::dock_style(ui.style());
            DockArea::new(dock)
                .style(style)
                .show_leaf_close_all_buttons(false)
                .show_leaf_collapse_buttons(false)
                .show_inside(ui, &mut Viewer { state, w });
        });
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::BACKGROUND))
        .show(ui, |ui| canvas::show(ui, state, w));
}

fn toasts(ctx: &egui::Context, state: &mut State) {
    if state.toasts.is_empty() {
        return;
    }
    let mut closed = None;
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -86.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            for (index, toast) in state.toasts.iter().enumerate() {
                let color = match toast.tone {
                    Tone::Good => theme::GREEN,
                    Tone::Bad => theme::RED,
                };
                let shown = Frame::new()
                    .fill(theme::BACKGROUND)
                    .stroke(egui::Stroke::new(1.0, color))
                    .corner_radius(4.0)
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.set_max_width(520.0);
                        ui.add(egui::Label::new(RichText::new(&toast.text)).wrap());
                    });
                if shown.response.interact(egui::Sense::click()).clicked() {
                    closed = Some(index);
                }
            }
        });
    if let Some(index) = closed {
        state.toasts.remove(index);
    }
}

/// Commas, semicolons or tabs, whichever the first line uses, with quotes.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or("");
    let separator = [';', '\t', ',']
        .into_iter()
        .max_by_key(|s| first.matches(*s).count())
        .unwrap_or(',');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c if c == separator && !quoted => row.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let look = (
            self.state.settings.high_contrast,
            self.state.settings.text_size,
        );
        if self.look != Some(look) {
            theme::apply(&ctx, look.0, look.1);
            self.look = Some(look);
            // The style of this frame is already set; the next one is right.
            ctx.request_repaint();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.state.may_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.guarded(AfterSave::Quit);
        }
        self.work(&ctx);
        self.layout(ui);
        self.window_title(&ctx);
        if !ctx.input(|i| i.pointer.any_down()) {
            self.save_settings();
        }
        self.schedule_repaint(&ctx);
        if !self.state.queue.is_empty() || self.state.go_on.is_some() {
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self) {
        let connected = self.shared.lock().controller.state().is_connected();
        self.shared.lock().controller.disconnect();
        // A job stopped here can be resumed at the next start.
        unfinished::follow(&mut self.state, &self.shared.lock());
        self.save_settings();
        self.drop_backup();
        if connected {
            // Time for the machine to receive its stop.
            std::thread::sleep(Duration::from_millis(400));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_variants() {
        assert_eq!(parse_csv("a,b\n1,2\n"), [["a", "b"], ["1", "2"]]);
        assert_eq!(
            parse_csv("\u{feff}a;b\r\n1,5;2"),
            [["a", "b"], ["1,5", "2"]]
        );
        assert_eq!(
            parse_csv("n,t\nx,\"a \"\"b\"\", c\"\n\n"),
            [["n", "t"], ["x", "a \"b\", c"]]
        );
        assert!(parse_csv("").is_empty());
    }
}
