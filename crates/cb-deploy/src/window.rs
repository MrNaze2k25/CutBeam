//! The installer window. The beam cuts the ring of the logo while files are
//! written, and the logo is whole when the work is done.

use crate::setup::{PROGRAM, Plan, SetupError, System, VERSION, install, uninstall, update};
use cb_brand::{logo, theme};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Frame, Layout, Margin, Panel, Pos2, Rect, RichText, Sense,
    Stroke, TextEdit, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

pub const SIZE: egui::Vec2 = vec2(720.0, 440.0);
/// How long an update waits for CutBeam to close.
pub const PATIENCE: Duration = Duration::from_secs(30);
const SIDE: f32 = 250.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Fr,
    En,
}

impl Lang {
    fn t<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Fr => fr,
            Self::En => en,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Install,
    /// Asked by CutBeam, which is closing: no question, and it opens again.
    Update,
    Uninstall,
}

#[derive(Debug)]
enum Page {
    Start,
    Working,
    Done,
    Failed(SetupError),
}

enum News {
    Progress(f32),
    End(Result<(), SetupError>),
}

pub struct Window {
    pub lang: Lang,
    /// Opened again after an update.
    pub project: Option<PathBuf>,
    job: Job,
    page: Page,
    folder: String,
    desktop_shortcut: bool,
    open_projects: bool,
    remove_settings: bool,
    open_after: bool,
    /// An older version is being replaced.
    update: bool,
    system: System,
    payload: &'static [u8],
    news: Option<Receiver<News>>,
    /// Progress wanted, and the smoother one on screen.
    target: f32,
    shown: f32,
}

impl Window {
    pub fn new(
        ctx: &egui::Context,
        job: Job,
        folder: PathBuf,
        system: System,
        payload: &'static [u8],
    ) -> Self {
        theme::apply(ctx, false, 14.0);
        Self {
            lang: Lang::default(),
            project: None,
            job,
            page: Page::Start,
            folder: folder.display().to_string(),
            desktop_shortcut: true,
            open_projects: true,
            remove_settings: false,
            open_after: true,
            update: job == Job::Install && system.installed_folder().is_some(),
            system,
            payload,
            news: None,
            target: 0.0,
            shown: 0.0,
        }
    }

    /// Starts the work in the background.
    pub fn start(&mut self, ctx: &egui::Context) {
        let (sender, receiver) = channel();
        self.news = Some(receiver);
        self.page = Page::Working;
        (self.target, self.shown) = (0.0, 0.0);
        let folder = PathBuf::from(self.folder.trim());
        let plan = Plan {
            folder: folder.clone(),
            desktop_shortcut: self.desktop_shortcut,
            open_projects: self.open_projects,
        };
        let (job, system, payload) = (self.job, self.system.clone(), self.payload);
        let with_settings = self.remove_settings;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let tell = |sender: &Sender<News>, news| {
                // The window may be gone; the work still ends properly.
                let _ = sender.send(news);
                ctx.request_repaint();
            };
            let mut progress = |p| tell(&sender, News::Progress(p));
            let result = match job {
                Job::Install => install(&plan, &system, payload, &mut progress),
                Job::Update => update(&folder, &system, payload, PATIENCE, &mut progress),
                Job::Uninstall => uninstall(&folder, &system, with_settings, &mut progress),
            };
            tell(&sender, News::End(result));
        });
    }

    pub fn is_done(&self) -> bool {
        matches!(self.page, Page::Done)
    }

    fn listen(&mut self, ctx: &egui::Context) {
        let mut end = None;
        for news in self.news.iter().flat_map(Receiver::try_iter) {
            match news {
                News::Progress(p) => self.target = p,
                News::End(result) => end = Some(result),
            }
        }
        if let Some(Err(problem)) = end {
            self.news = None;
            self.page = Page::Failed(problem);
        }
        if matches!(self.page, Page::Working) {
            // Slow enough to be followed, never slower than two seconds.
            let dt = ctx.input(|i| i.stable_dt).min(0.05);
            self.shown = (self.shown + dt * 0.8).min(self.target);
            if self.shown >= 1.0 {
                self.news = None;
                self.page = Page::Done;
                if self.job == Job::Update {
                    self.open_program();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            ctx.request_repaint();
        }
    }

    fn open_program(&self) {
        let folder = PathBuf::from(self.folder.trim());
        let mut command = std::process::Command::new(folder.join(PROGRAM));
        command.current_dir(&folder).args(&self.project);
        // CutBeam is installed either way; the shortcut remains.
        let _ = command.spawn();
    }

    fn explain(&self, problem: &SetupError) -> String {
        if self.lang == Lang::En {
            return match problem {
                SetupError::Running => "CutBeam is open. Close it, then try again.".into(),
                other => other.to_string(),
            };
        }
        match problem {
            SetupError::Running => "CutBeam est ouvert. Fermez-le, puis réessayez.".into(),
            SetupError::EmptyPayload | SetupError::BadPayload(_) => {
                "Ce fichier d'installation est incomplet ou abîmé. Téléchargez-le de nouveau."
                    .into()
            }
            SetupError::BadFolder => {
                "Choisissez un dossier complet, par exemple C:\\Logiciels\\CutBeam.".into()
            }
            SetupError::NotInstalled => "CutBeam n'est pas installé dans ce dossier.".into(),
            SetupError::File { path, source } => {
                format!("Impossible d'écrire {} : {source}", path.display())
            }
            SetupError::Registry(e) => format!("Le registre Windows a refusé une écriture : {e}"),
            SetupError::Shortcut(e) => format!("Le raccourci n'a pas pu être créé : {e}"),
        }
    }

    fn side(&self, ui: &Ui, area: Rect) {
        let painter = ui.painter().with_clip_rect(area);
        painter.rect_filled(area, 0.0, theme::FIELD);
        // The grid of a laser bed.
        let line = Stroke::new(1.0, Color32::from_rgb(0x20, 0x25, 0x2C));
        let step = 25.0;
        for i in 0..=(area.width() / step) as u32 {
            painter.vline(area.left() + i as f32 * step, area.y_range(), line);
        }
        for i in 0..=(area.height() / step) as u32 {
            painter.hline(area.x_range(), area.top() + i as f32 * step, line);
        }
        let size = 132.0;
        let center = pos2(area.center().x, area.top() + 172.0);
        let place = Rect::from_center_size(center, vec2(size, size));
        let cut = match self.page {
            Page::Working => self.shown,
            _ => 1.0,
        };
        // Removing plays the cut backwards.
        let cut = match (self.job, &self.page) {
            (Job::Uninstall, Page::Working) => 1.0 - self.shown,
            (Job::Uninstall, Page::Done) => 0.0,
            _ => cut,
        };
        logo::paint_logo_cut(&painter, place, cut);
        let text = |y: f32, text: &str, size: f32, color| {
            painter.text(
                pos2(center.x, area.top() + y),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(size),
                color,
            );
        };
        text(276.0, "CutBeam", 28.0, theme::TEXT);
        let line = self
            .lang
            .t("Gravure et découpe laser", "Laser engraving and cutting");
        text(306.0, line, 13.5, theme::MUTED);
        text(
            area.height() - 24.0,
            &format!("Version {VERSION}"),
            12.0,
            theme::MUTED,
        );
    }

    /// Languages, minimise and close, at the top of the page.
    fn title_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (lang, name) in [(Lang::Fr, "FR"), (Lang::En, "EN")] {
                let color = if self.lang == lang {
                    theme::CYAN_BRIGHT
                } else {
                    theme::MUTED
                };
                let text = RichText::new(name).color(color).size(12.5);
                if ui.add(egui::Button::new(text).frame(false)).clicked() {
                    self.lang = lang;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let name = self.lang.t("Fermer", "Close").to_owned();
                let busy = matches!(self.page, Page::Working);
                if window_button(ui, &name, !busy, true).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
                let name = self.lang.t("Réduire", "Minimise");
                if window_button(ui, name, true, false).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let title = if self.update {
            lang.t("Mettre CutBeam à jour", "Update CutBeam")
        } else {
            lang.t("Installer CutBeam", "Install CutBeam")
        };
        ui.label(RichText::new(title).size(24.0));
        let text = lang.t(
            "Pour vous seul, sans droits d'administrateur.",
            "For you only, without administrator rights.",
        );
        ui.label(RichText::new(text).color(theme::MUTED));
        ui.add_space(20.0);
        let name = lang.t("Dossier", "Folder");
        ui.label(name);
        ui.horizontal(|ui| {
            let browse = lang.t("Parcourir…", "Browse…");
            let field = TextEdit::singleline(&mut self.folder)
                .desired_width(ui.available_width() - 105.0)
                .margin(Margin::symmetric(8, 6));
            let field = ui.add(field);
            ui.ctx()
                .accesskit_node_builder(field.id, |node| node.set_label(name));
            let button = egui::Button::new(browse).min_size(vec2(92.0, 30.0));
            if ui.add(button).clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                // The chosen folder holds the new one, unless it already is it.
                let own = dir.file_name().is_some_and(|n| n == "CutBeam");
                let dir = if own { dir } else { dir.join("CutBeam") };
                self.folder = dir.display().to_string();
            }
        });
        ui.add_space(14.0);
        ui.checkbox(
            &mut self.desktop_shortcut,
            lang.t("Raccourci sur le bureau", "Shortcut on the desktop"),
        );
        ui.checkbox(
            &mut self.open_projects,
            lang.t(
                "Ouvrir les fichiers .cutbeam avec CutBeam",
                "Open .cutbeam files with CutBeam",
            ),
        );
    }

    fn farewell(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let title = lang.t("Désinstaller CutBeam", "Remove CutBeam");
        ui.label(RichText::new(title).size(24.0));
        ui.add_space(6.0);
        let text = lang.t(
            "Le programme et ses raccourcis seront supprimés. Vos projets restent où ils sont.",
            "The program and its shortcuts will be deleted. Your projects stay where they are.",
        );
        ui.add(egui::Label::new(RichText::new(text).color(theme::MUTED)).wrap());
        ui.add_space(18.0);
        ui.add(egui::Label::new(&self.folder).truncate());
        ui.add_space(10.0);
        ui.checkbox(
            &mut self.remove_settings,
            lang.t("Supprimer aussi mes réglages", "Also delete my settings"),
        );
    }

    fn working(&self, ui: &mut Ui) {
        let text = match self.job {
            Job::Install => self.lang.t("Installation…", "Installing…"),
            Job::Update => self.lang.t("Mise à jour…", "Updating…"),
            Job::Uninstall => self.lang.t("Désinstallation…", "Removing…"),
        };
        ui.label(RichText::new(text).size(24.0));
        ui.add_space(24.0);
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        let percent = f64::from(self.shown * 100.0).round();
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::new(egui::Role::ProgressIndicator);
            info.value = Some(percent);
            info.label = Some(text.to_owned());
            info
        });
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, theme::RAISED);
        let mut done = rect;
        done.set_width(rect.width() * self.shown);
        painter.rect_filled(done, 3.0, theme::CYAN);
        painter.circle_filled(done.right_center(), 6.0, theme::CYAN_BRIGHT);
        ui.add_space(8.0);
        ui.label(RichText::new(format!("{percent:.0} %")).color(theme::MUTED));
    }

    fn done(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let (title, text) = match self.job {
            Job::Install => (
                lang.t("CutBeam est prêt", "CutBeam is ready"),
                lang.t(
                    "Vous le trouverez dans le menu Démarrer. Pas de machine sous la main ? Le bouton Simuler du panneau Laser permet de tout essayer.",
                    "You will find it in the Start menu. No machine at hand? The Simulate button of the Laser panel lets you try everything.",
                ),
            ),
            Job::Update => (
                lang.t("CutBeam est à jour", "CutBeam is up to date"),
                lang.t("Il redémarre.", "It is starting again."),
            ),
            Job::Uninstall => (
                lang.t("CutBeam est désinstallé", "CutBeam is removed"),
                lang.t("Vos projets n'ont pas bougé.", "Your projects were not touched."),
            ),
        };
        ui.label(RichText::new(title).size(24.0));
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(text).color(theme::MUTED)).wrap());
        if self.job == Job::Install {
            ui.add_space(20.0);
            ui.checkbox(
                &mut self.open_after,
                lang.t("Ouvrir CutBeam", "Open CutBeam"),
            );
        }
    }

    fn failed(&self, ui: &mut Ui, problem: &SetupError) {
        let title = self.lang.t("Ça n'a pas marché", "It did not work");
        ui.label(RichText::new(title).size(24.0));
        ui.add_space(10.0);
        let text = RichText::new(self.explain(problem)).color(theme::RED);
        ui.add(egui::Label::new(text).wrap());
    }

    fn buttons(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| match self.page {
            Page::Start => {
                let (text, fill) = match (self.job, self.update) {
                    (Job::Install, false) => (lang.t("Installer", "Install"), theme::CYAN),
                    (Job::Install, true) | (Job::Update, _) => {
                        (lang.t("Mettre à jour", "Update"), theme::CYAN)
                    }
                    (Job::Uninstall, _) => (lang.t("Désinstaller", "Remove"), theme::RED),
                };
                if big_button(ui, text, Some(fill)).clicked() {
                    self.start(&ui.ctx().clone());
                }
                if big_button(ui, lang.t("Annuler", "Cancel"), None).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Page::Working => {}
            Page::Done => {
                let text = lang.t("Terminer", "Finish");
                if big_button(ui, text, Some(theme::CYAN)).clicked() {
                    if self.job == Job::Install && self.open_after {
                        self.open_program();
                    }
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Page::Failed(_) => {
                let text = lang.t("Réessayer", "Try again");
                if big_button(ui, text, Some(theme::CYAN)).clicked() {
                    if self.job == Job::Update {
                        self.start(&ui.ctx().clone());
                    } else {
                        self.page = Page::Start;
                    }
                }
                if big_button(ui, lang.t("Fermer", "Close"), None).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            }
        });
    }
}

fn big_button(ui: &mut Ui, text: &str, fill: Option<Color32>) -> egui::Response {
    let mut label = RichText::new(text).size(15.0);
    if fill.is_some() {
        label = label.color(Color32::WHITE).strong();
    }
    let mut button = egui::Button::new(label)
        .min_size(vec2(118.0, 36.0))
        .corner_radius(4.0);
    if let Some(fill) = fill {
        button = button.fill(fill);
    }
    ui.add(button)
}

/// Close or minimise.
fn window_button(ui: &mut Ui, name: &str, enabled: bool, close: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 24.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let painter = ui.painter();
    if enabled && response.hovered() {
        let fill = if close { theme::RED } else { theme::HOVER };
        painter.rect_filled(rect, theme::ROUNDING, fill);
    }
    let color = if enabled {
        theme::TEXT
    } else {
        theme::DISABLED
    };
    let stroke = Stroke::new(1.5, color);
    let c = rect.center();
    let segment = |a: (f32, f32), b: (f32, f32)| {
        let points: [Pos2; 2] = [c + vec2(a.0, a.1), c + vec2(b.0, b.1)];
        painter.line_segment(points, stroke);
    };
    if close {
        segment((-4.5, -4.5), (4.5, 4.5));
        segment((-4.5, 4.5), (4.5, -4.5));
    } else {
        segment((-5.0, 3.0), (5.0, 3.0));
    }
    response
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.listen(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && matches!(self.page, Page::Working) {
            // Stopping half way would leave a broken copy.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        let full = ui.max_rect();
        // Drag the window by any empty place.
        let ground = ui.interact(full, ui.unique_id().with("ground"), Sense::drag());
        if ground.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        Panel::left("side")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(SIDE)
            .frame(Frame::NONE)
            .show(ui, |ui| self.side(ui, ui.max_rect()));
        let frame = Frame::new().fill(theme::PANEL).inner_margin(Margin {
            left: 34,
            right: 26,
            top: 14,
            bottom: 24,
        });
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            self.title_bar(ui);
            let area = ui.available_rect_before_wrap();
            let (page, buttons) = area.split_top_bottom_at_y(area.bottom() - 40.0);
            ui.scope_builder(UiBuilder::new().max_rect(page), |ui| {
                ui.add_space(34.0);
                // Taken out to show the error while the page is borrowed.
                match std::mem::replace(&mut self.page, Page::Start) {
                    Page::Failed(problem) => {
                        self.failed(ui, &problem);
                        self.page = Page::Failed(problem);
                    }
                    Page::Start => match self.job {
                        Job::Install | Job::Update => self.welcome(ui),
                        Job::Uninstall => self.farewell(ui),
                    },
                    Page::Working => {
                        self.page = Page::Working;
                        self.working(ui);
                    }
                    Page::Done => {
                        self.page = Page::Done;
                        self.done(ui);
                    }
                }
            });
            ui.scope_builder(UiBuilder::new().max_rect(buttons), |ui| self.buttons(ui));
        });
        ui.painter().rect_stroke(
            full,
            0.0,
            Stroke::new(1.0, theme::BORDER),
            egui::StrokeKind::Inside,
        );
        if matches!(self.page, Page::Working) {
            ui.set_cursor_icon(CursorIcon::Progress);
        }
    }
}
