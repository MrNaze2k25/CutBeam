//! Small windows: arrays, offset, QR code, text, material test, machine
//! assistant, start confirmation, unsaved changes and about.

use crate::actions::{Action, Dialog};
use crate::bending::{self, HingeForm};
use crate::cutout::{self, CutoutForm};
use crate::feedback::{self, Draft, Topic};
use crate::i18n::Explain;
use crate::jobs::Job;
use crate::machine_panels::{
    choose_profile, confidence_note, connect, port_combo, profile_picker, simulate, stats_grid,
};
use crate::making::{self, NestForm, TraceForm};
use crate::models::{self, ModelForm, SeriesForm};
use crate::photo::{self, PhotoForm};
use crate::selling::{self, PriceForm};
use crate::splitting::{self, JigForm, TileForm};
use crate::state::{AfterSave, State, Tone};
use crate::stock::{self, StockForm};
use crate::test_photo::{self, ReadForm};
use crate::theme;
use crate::unfinished;
use crate::widgets::{Number, call_it, form, length, number, row, strong_button, whole};
use cb_cam::{MaterialTest, StartMode, Warning};
use cb_controller::online::{OnlineError, fetch_catalog, search_url};
use cb_controller::{Catalog, ControllerState, PortInfo};
use cb_core::boxes::BoxOptions;
use cb_core::kurbo::BezPath;
use cb_core::{Command, NewShape, OffsetCorner, ShapeKind, TextShape};
use cb_mcp::Workspace;
use eframe::egui::{self, RichText, TextEdit, Ui, vec2};
use std::sync::mpsc::{Receiver, channel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Canvas,
    Files,
    Shortcuts,
    Mcp,
}

pub struct OffsetForm {
    pub distance: f64,
    inside: bool,
    corner: OffsetCorner,
    replace: bool,
}

pub struct GridForm {
    columns: u32,
    rows: u32,
    gap_x: f64,
    gap_y: f64,
}

pub struct CircularForm {
    count: u32,
    pub center: [f64; 2],
    angle: f64,
    rotate: bool,
}

pub struct QrForm {
    text: String,
    size: f64,
}

#[derive(Default)]
pub struct Assistant {
    /// Offer the matching profiles once the machine has answered.
    pub greet: bool,
    download: Option<Receiver<Result<Catalog, OnlineError>>>,
    material: String,
}

pub struct Dialogs {
    open: Vec<Dialog>,
    pub settings_tab: SettingsTab,
    /// Action waiting for its new shortcut.
    pub capturing: Option<Action>,
    pub offset: OffsetForm,
    pub grid: GridForm,
    pub circular: CircularForm,
    pub qr: QrForm,
    pub trace: TraceForm,
    pub box_options: BoxOptions,
    pub hinge: HingeForm,
    pub nest: NestForm,
    pub price: PriceForm,
    pub photo: PhotoForm,
    pub cutout: CutoutForm,
    pub tiles: TileForm,
    pub jig: JigForm,
    pub read: ReadForm,
    pub models: ModelForm,
    pub series: SeriesForm,
    pub stock: StockForm,
    pub test: MaterialTest,
    pub assistant: Assistant,
    pub feedback: Draft,
    pub ports: Vec<PortInfo>,
    pub console_line: String,
    pub wants_csv: bool,
    /// Asks where the head is.
    pub locate: bool,
    /// Job computed and waiting for the user's go.
    pub ready: Option<Job>,
    pub recovery: Option<Box<cb_core::Project>>,
}

impl Default for Dialogs {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            settings_tab: SettingsTab::default(),
            capturing: None,
            offset: OffsetForm {
                distance: 2.0,
                inside: false,
                corner: OffsetCorner::Round,
                replace: false,
            },
            grid: GridForm {
                columns: 3,
                rows: 2,
                gap_x: 2.0,
                gap_y: 2.0,
            },
            circular: CircularForm {
                count: 6,
                center: [150.0, 100.0],
                angle: 360.0,
                rotate: true,
            },
            qr: QrForm {
                text: String::new(),
                size: 30.0,
            },
            trace: TraceForm::default(),
            box_options: BoxOptions::default(),
            hinge: HingeForm::default(),
            nest: NestForm::default(),
            price: PriceForm::default(),
            photo: PhotoForm::default(),
            cutout: CutoutForm::default(),
            tiles: TileForm::default(),
            jig: JigForm::default(),
            read: ReadForm::default(),
            models: ModelForm::default(),
            series: SeriesForm::default(),
            stock: StockForm::default(),
            test: MaterialTest::default(),
            assistant: Assistant::default(),
            feedback: Draft::default(),
            ports: Vec::new(),
            console_line: String::new(),
            wants_csv: false,
            locate: false,
            ready: None,
            recovery: None,
        }
    }
}

impl Dialogs {
    pub fn open(&mut self, dialog: Dialog) {
        // One window serves the three kinds of feedback.
        let dialog = match dialog {
            Dialog::Idea => {
                self.feedback.topic = Topic::Idea;
                Dialog::Bug
            }
            Dialog::Review => {
                self.feedback.topic = Topic::Review;
                Dialog::Bug
            }
            Dialog::Bug => {
                self.feedback.topic = Topic::Bug;
                Dialog::Bug
            }
            other => other,
        };
        if dialog == Dialog::MachineAssistant {
            self.ports = cb_controller::list_ports();
        }
        if !self.open.contains(&dialog) {
            self.open.push(dialog);
        }
    }

    pub fn close(&mut self, dialog: Dialog) {
        self.open.retain(|d| *d != dialog);
    }

    /// Escape closes the last window before it reaches the tools.
    pub fn close_with_escape(&mut self, ctx: &egui::Context) {
        let escape = || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        // Questions come before everything else.
        if (self.ready.is_some() || self.locate) && !ctx.any_popup_open() {
            if escape() {
                self.ready = None;
                self.locate = false;
            }
            return;
        }
        if self.open.is_empty() || self.capturing.is_some() || ctx.any_popup_open() {
            return;
        }
        if escape() {
            self.open.pop();
        }
    }

    pub fn is_open(&self, dialog: Dialog) -> bool {
        self.open.contains(&dialog)
    }
}

fn title(dialog: Dialog, state: &State) -> String {
    match dialog {
        Dialog::Bug => state.t("Retours", "Feedback").to_owned(),
        other => Action::Show(other)
            .label(state.lang())
            .trim_end_matches('…')
            .to_owned(),
    }
}

pub fn show(ctx: &egui::Context, state: &mut State, w: &mut Workspace) {
    if !state.dialogs.is_open(Dialog::Check) {
        crate::checks::closed(state);
    }
    for dialog in state.dialogs.open.clone() {
        let mut open = true;
        let screen = ctx.content_rect();
        let size = match dialog {
            Dialog::Settings => vec2(740.0, 480.0),
            Dialog::Tune => vec2(1200.0, 740.0),
            Dialog::Bug => feedback::WINDOW_SIZE,
            Dialog::MachineAssistant => vec2(520.0, 460.0),
            _ => vec2(360.0, 120.0),
        };
        let fixed = matches!(dialog, Dialog::Settings | Dialog::Tune);
        // The checks point at the drawing: do not hide it.
        let (place, pivot) = if dialog == Dialog::Check {
            let corner = state.view.area.left_top() + vec2(12.0, 12.0);
            (corner, egui::Align2::LEFT_TOP)
        } else {
            (screen.center(), egui::Align2::CENTER_CENTER)
        };
        let mut window = egui::Window::new(title(dialog, state))
            .id(egui::Id::unique(("dialog", dialog)))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(place)
            .pivot(pivot)
            .constrain(true)
            .default_width(size.x)
            .max_height(screen.height() - 60.0);
        if fixed {
            window = window.fixed_size(size.min(screen.size() - vec2(40.0, 90.0)));
        }
        window.show(ctx, |ui| content(ui, dialog, state, w));
        if !open {
            state.dialogs.close(dialog);
            if dialog == Dialog::Settings {
                state.dialogs.capturing = None;
            }
        }
    }
    confirm_start(ctx, state, w);
    crate::laser_panels::locate(ctx, state, w);
    unsaved(ctx, state, w);
    recovery(ctx, state, w);
}

fn content(ui: &mut Ui, dialog: Dialog, state: &mut State, w: &mut Workspace) {
    match dialog {
        Dialog::Settings => crate::settings_window::show(ui, state, w),
        Dialog::Tune => crate::tune::show(ui, state, w),
        Dialog::MachineAssistant => assistant(ui, state, w),
        Dialog::MaterialTest => material_test(ui, state, w),
        Dialog::Offset => offset(ui, state, w),
        Dialog::GridArray => grid(ui, state, w),
        Dialog::CircularArray => circular(ui, state, w),
        Dialog::QrCode => qr(ui, state, w),
        Dialog::Trace => making::trace_window(ui, state, w),
        Dialog::BoxMaker => making::box_window(ui, state, w),
        Dialog::Hinge => bending::window(ui, state, w),
        Dialog::Nest => making::nest_window(ui, state, w),
        Dialog::Check => crate::checks::window(ui, state, w),
        Dialog::Price => selling::window(ui, state, w),
        Dialog::Photo => photo::window(ui, state, w),
        Dialog::Cutout => cutout::window(ui, state, w),
        Dialog::Tiles => splitting::tiles_window(ui, state, w),
        Dialog::Jig => splitting::jig_window(ui, state, w),
        Dialog::ReadTest => test_photo::window(ui, state, w),
        Dialog::Models => models::models_window(ui, state, w),
        Dialog::Series => models::series_window(ui, state, w),
        Dialog::History => crate::history::window(ui, state, w),
        Dialog::Stock => stock::window(ui, state, w),
        Dialog::Resume => unfinished::window(ui, state, w),
        Dialog::TextEditor => text_editor(ui, state, w),
        Dialog::Bug | Dialog::Idea | Dialog::Review => {
            ui.set_width(feedback::WINDOW_SIZE.x);
            feedback::show(ui, state, w);
        }
        Dialog::About => about(ui, state),
        Dialog::Preview | Dialog::Rotary => {}
    }
}

/// Runs the command of a form and closes it when it worked.
pub fn finish(state: &mut State, w: &mut Workspace, dialog: Dialog, command: Command) {
    let revision = w.registry.revision();
    state.run_and_select(w, command);
    if w.registry.revision() != revision {
        state.dialogs.close(dialog);
    }
}

fn offset(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let f = &mut state.dialogs.offset;
    form("offset").show(ui, |ui| {
        let name = lang.t("Distance", "Distance");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.distance, 0.01..=1000.0, name);
        });
        row(ui, lang.t("Côté", "Side"), |ui| {
            ui.selectable_value(&mut f.inside, false, lang.t("Extérieur", "Outside"));
            ui.selectable_value(&mut f.inside, true, lang.t("Intérieur", "Inside"));
        });
        row(ui, lang.t("Angles", "Corners"), |ui| {
            for (corner, fr, en) in [
                (OffsetCorner::Round, "Ronds", "Round"),
                (OffsetCorner::Miter, "Vifs", "Sharp"),
                (OffsetCorner::Bevel, "Coupés", "Bevelled"),
            ] {
                ui.selectable_value(&mut f.corner, corner, lang.t(fr, en));
            }
        });
    });
    ui.checkbox(
        &mut f.replace,
        lang.t("Supprimer l'original", "Delete the original"),
    );
    let command = Command::OffsetShapes {
        ids: state.selection.clone(),
        distance_mm: if f.inside { -f.distance } else { f.distance },
        corner: f.corner,
        delete_originals: f.replace,
    };
    if strong_button(ui, true, lang.t("Décaler", "Offset")).clicked() {
        finish(state, w, Dialog::Offset, command);
    }
}

fn grid(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let f = &mut state.dialogs.grid;
    form("grid").show(ui, |ui| {
        let name = lang.t("Colonnes", "Columns");
        row(ui, name, |ui| whole(ui, &mut f.columns, 1..=500, name));
        let name = lang.t("Lignes", "Rows");
        row(ui, name, |ui| whole(ui, &mut f.rows, 1..=500, name));
        let name = lang.t("Espace en X", "Gap in X");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.gap_x, -5000.0..=5000.0, name)
        });
        let name = lang.t("Espace en Y", "Gap in Y");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.gap_y, -5000.0..=5000.0, name)
        });
    });
    let command = Command::GridArray {
        ids: state.selection.clone(),
        columns: f.columns,
        rows: f.rows,
        gap_x_mm: f.gap_x,
        gap_y_mm: f.gap_y,
    };
    if let Some(b) = w.project.bounds(&state.selection) {
        let total = |size: f64, n: u32, gap: f64| f64::from(n) * (size + gap) - gap;
        let (x, y) = (
            total(b.width(), f.columns, f.gap_x),
            total(b.height(), f.rows, f.gap_y),
        );
        let show = |v: f64| format!("{:.*}", unit.decimals(), unit.show(v));
        ui.weak(format!("{} × {} {}", show(x), show(y), unit.name()));
    }
    if strong_button(ui, true, lang.t("Créer", "Create")).clicked() {
        finish(state, w, Dialog::GridArray, command);
    }
}

fn circular(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let bed = w.project.bed.rect().center();
    let f = &mut state.dialogs.circular;
    form("circular").show(ui, |ui| {
        let name = lang.t("Exemplaires", "Copies");
        row(ui, name, |ui| whole(ui, &mut f.count, 2..=1000, name));
        row(ui, lang.t("Centre", "Center"), |ui| {
            for (value, name) in f.center.iter_mut().zip(["X", "Y"]) {
                ui.label(name);
                length(ui, unit, value, -10_000.0..=10_000.0, name);
            }
            if ui.button(lang.t("Plateau", "Bed")).clicked() {
                f.center = [bed.x, bed.y];
            }
        });
        let name = lang.t("Angle total", "Total angle");
        row(ui, name, |ui| {
            let look = Number {
                range: -360.0..=360.0,
                speed: 1.0,
                decimals: 1,
                suffix: "°",
            };
            number(ui, &mut f.angle, look, name);
        });
    });
    let label = lang.t("Tourner les copies", "Rotate the copies");
    ui.checkbox(&mut f.rotate, label);
    let command = Command::CircularArray {
        ids: state.selection.clone(),
        count: f.count,
        center: f.center,
        total_angle_deg: f.angle,
        rotate_copies: f.rotate,
    };
    if strong_button(ui, true, lang.t("Créer", "Create")).clicked() {
        finish(state, w, Dialog::CircularArray, command);
    }
}

fn qr(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let f = &mut state.dialogs.qr;
    let name = lang.t("Texte ou adresse", "Text or address");
    ui.label(name);
    let field = TextEdit::multiline(&mut f.text)
        .desired_rows(3)
        .desired_width(340.0);
    call_it(&ui.add(field), name);
    form("qr").show(ui, |ui| {
        let name = lang.t("Côté", "Side");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.size, 5.0..=1000.0, name)
        });
    });
    let hint = lang.t(
        "Mettez-le sur un calque en remplissage.",
        "Put it on a layer in fill mode.",
    );
    ui.weak(hint);
    let ready = !f.text.trim().is_empty();
    if !strong_button(ui, ready, lang.t("Créer", "Create")).clicked() {
        return;
    }
    match cb_core::qr::qr_path(f.text.trim(), f.size) {
        Ok(path) => {
            let center = state.view.center;
            let mut shape = NewShape::path(state.layer, path).at(center.x, center.y);
            shape.name = "QR".into();
            finish(state, w, Dialog::QrCode, Command::add(shape));
        }
        Err(_) => {
            let text = lang.t(
                "Ce texte est trop long pour un code QR.",
                "This text is too long for a QR code.",
            );
            state.toast(Tone::Bad, text);
        }
    }
}

fn text_editor(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let Some((id, mut spec)) = state.selected_text(w) else {
        return state.dialogs.close(Dialog::TextEditor);
    };
    let lang = state.lang();
    // An empty field is allowed while typing, but not in the project.
    let key = ui.scope_id().with(("text", id));
    let mut text = ui
        .data(|d| d.get_temp::<String>(key))
        .unwrap_or_else(|| spec.text.clone());
    let output = TextEdit::multiline(&mut text)
        .desired_rows(4)
        .desired_width(340.0)
        .show(ui);
    call_it(&output.response, lang.t("Texte", "Text"));
    let first = ui.data(|d| d.get_temp::<bool>(key.with("seen"))).is_none();
    if first {
        output.response.request_focus();
        ui.data_mut(|d| d.insert_temp(key.with("seen"), true));
    }
    if output.response.changed() {
        if text.trim().is_empty() {
            ui.data_mut(|d| d.insert_temp(key, text));
        } else {
            ui.data_mut(|d| d.remove::<String>(key));
            spec.text = text;
            let kind = ShapeKind::Text(TextShape {
                spec,
                outline: BezPath::new(),
            });
            // One undo step for the whole edit.
            let gesture = u64::MAX - id.0;
            let command = Command::SetShapeKind { id, kind };
            let result = w
                .registry
                .execute_in_gesture(&mut w.project, command, gesture);
            if let Err(e) = result {
                state.problem(&e);
            }
        }
    }
    ui.weak(lang.t(
        "Codes possibles : {serial}, {date}, {time}, {csv:1}",
        "Codes you can use: {serial}, {date}, {time}, {csv:1}",
    ));
    if strong_button(ui, true, lang.t("Terminé", "Done")).clicked() {
        ui.data_mut(|d| {
            d.remove::<String>(key);
            d.remove::<bool>(key.with("seen"));
        });
        state.dialogs.close(Dialog::TextEditor);
    }
}

fn material_test(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let max_speed = w.settings.max_speed_mm_min;
    let t = &mut state.dialogs.test;
    let intro = lang.t(
        "Une grille de carrés : la puissance change par colonne, la vitesse par ligne.",
        "A grid of squares: power changes with the column, speed with the row.",
    );
    ui.add(egui::Label::new(intro).wrap());
    let percent = || Number {
        range: 1.0..=100.0,
        speed: 0.5,
        decimals: 0,
        suffix: " %",
    };
    let speed = || Number {
        range: 1.0..=max_speed,
        speed: 20.0,
        decimals: 0,
        suffix: " mm/min",
    };
    let (from, to) = (lang.t("de", "from"), lang.t("à", "to"));
    form("test").show(ui, |ui| {
        row(ui, lang.t("Test", "Test"), |ui| {
            ui.selectable_value(&mut t.cut, false, lang.t("Gravure", "Engraving"));
            ui.selectable_value(&mut t.cut, true, lang.t("Découpe", "Cutting"));
        });
        row(ui, lang.t("Puissance", "Power"), |ui| {
            ui.label(from);
            number(ui, &mut t.power_pct.0, percent(), "Power min");
            ui.label(to);
            number(ui, &mut t.power_pct.1, percent(), "Power max");
        });
        row(ui, lang.t("Vitesse", "Speed"), |ui| {
            ui.label(from);
            number(ui, &mut t.speed_mm_min.0, speed(), "Speed min");
            ui.label(to);
            number(ui, &mut t.speed_mm_min.1, speed(), "Speed max");
        });
        row(ui, lang.t("Grille", "Grid"), |ui| {
            whole(ui, &mut t.columns, 1..=20, lang.t("Colonnes", "Columns"));
            ui.label("×");
            whole(ui, &mut t.rows, 1..=20, lang.t("Lignes", "Rows"));
        });
        let name = lang.t("Carré", "Square");
        row(ui, name, |ui| {
            length(ui, unit, &mut t.cell_mm, 1.0..=200.0, name)
        });
        let name = lang.t("Écart", "Gap");
        row(ui, name, |ui| {
            length(ui, unit, &mut t.gap_mm, 0.0..=200.0, name)
        });
        if !t.cut {
            let name = lang.t("Intervalle", "Interval");
            row(ui, name, |ui| {
                length(ui, unit, &mut t.interval_mm, 0.01..=5.0, name)
            });
        }
        row(ui, "Passes", |ui| {
            whole(ui, &mut t.passes, 1..=50, "Passes")
        });
    });
    ui.checkbox(
        &mut t.labels,
        lang.t("Graver les valeurs", "Engrave the values"),
    );
    ui.checkbox(&mut t.air_assist, lang.t("Assistance d'air", "Air assist"));
    t.speed_mm_min.0 = t.speed_mm_min.0.min(max_speed);
    t.speed_mm_min.1 = t.speed_mm_min.1.min(max_speed);
    t.label_speed_mm_min = t.label_speed_mm_min.min(max_speed);
    let (x, y) = t.size();
    let show = |v: f64| format!("{:.*}", unit.decimals(), unit.show(v));
    ui.weak(format!("{} × {} {}", show(x), show(y), unit.name()));
    let test = t.clone();
    let ready = *w.controller.state() == ControllerState::Idle;
    ui.horizontal(|ui| {
        let start = strong_button(ui, ready, lang.t("Lancer le test", "Run the test")).clicked();
        let export = ui
            .button(lang.t("Enregistrer le G-code…", "Save the G-code…"))
            .clicked();
        if !start && !export {
            return;
        }
        state.settings.last_test = Some(test.clone());
        // In the middle of the bed, or as near as it fits.
        let center = w.project.bed.rect().center();
        let options = w.job_options(None);
        let result = test
            .toolpath(
                (center.x - x / 2.0).max(0.0),
                (center.y - y / 2.0).max(0.0),
                &options,
            )
            .and_then(|toolpath| {
                let gcode = cb_cam::to_gcode(&toolpath, &options)?;
                let timeline = cb_cam::Timeline::new(&toolpath, &options);
                let stats = cb_cam::JobStats::new(&toolpath, &timeline);
                Ok(Job {
                    toolpath,
                    timeline,
                    stats,
                    options,
                    gcode,
                    intervals: std::collections::HashMap::new(),
                    issues: Vec::new(),
                    title: Some(lang.t("Test de matériau", "Material test").to_owned()),
                })
            });
        match result {
            Ok(job) if start => state.dialogs.ready = Some(job),
            Ok(job) => state.job.export = Some(job.gcode),
            Err(e) => state.problem(&e),
        }
    });
    let label = lang.t("Lire la photo du test…", "Read the photo of the test…");
    if ui.button(label).clicked() {
        state.ask(Action::Show(Dialog::ReadTest));
    }
    if !ready {
        ui.weak(lang.t(
            "Connectez une machine pour lancer le test d'ici.",
            "Connect a machine to run the test from here.",
        ));
    }
}

fn assistant(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    ui.set_width(500.0);
    let lang = state.lang();
    ui.strong(lang.t("1. Reliez la machine", "1. Connect the machine"));
    let connected = w.controller.state().is_connected();
    ui.horizontal_wrapped(|ui| {
        if connected {
            let name = w.controller.firmware().map_or("", |i| i.kind.label());
            let text = lang.t("Machine reliée :", "Machine connected:");
            ui.colored_label(theme::GREEN, format!("{text} {name}"));
            return;
        }
        if *w.controller.state() == ControllerState::Connecting {
            ui.spinner();
            ui.label(lang.t("La machine démarre…", "The machine is starting…"));
            return;
        }
        port_combo(ui, state);
        let some = !state.settings.port_name.is_empty();
        let button = egui::Button::new(lang.t("Connecter", "Connect"));
        if ui.add_enabled(some, button).clicked() {
            connect(state, w);
        }
        if ui
            .button(lang.t("Essayer sans machine", "Try without a machine"))
            .clicked()
        {
            simulate(w);
        }
    });
    matches(ui, state, w);
    ui.separator();
    ui.strong(lang.t("2. Choisissez le modèle", "2. Choose the model"));
    if let Some(id) = profile_picker(ui, w, "assistant", lang.t("Choisir…", "Choose…")) {
        choose_profile(state, w, &id);
    }
    if let Some(p) = w.profile() {
        let homing = if p.has_homing {
            lang.t("avec prise d'origine", "with homing")
        } else {
            lang.t("sans prise d'origine", "without homing")
        };
        ui.label(format!(
            "{} W, {} nm, {:.0} × {:.0} mm, {:.0} mm/min, {homing}",
            p.optical_power_w, p.wavelength_nm, p.bed_width_mm, p.bed_height_mm, p.max_speed_mm_min
        ));
    }
    confidence_note(ui, state, w);
    ui.separator();
    ui.strong(lang.t("3. Réglages matériaux", "3. Material settings"));
    let count = w.profile().map_or(0, |p| p.materials.len());
    ui.label(match lang {
        crate::i18n::Lang::Fr => {
            format!("{count} réglages de départ, dans les préréglages.")
        }
        crate::i18n::Lang::En => {
            format!("{count} starting settings, in the presets.")
        }
    });
    web(ui, state, w);
}

/// Profiles that look like the connected machine.
fn matches(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let Some(info) = w
        .controller
        .firmware()
        .filter(|_| !w.controller.is_simulated())
    else {
        return;
    };
    let port = state
        .dialogs
        .ports
        .iter()
        .find(|p| p.name == state.settings.port_name);
    let found: Vec<(String, String, u32)> = w
        .catalog
        .matches(info, port)
        .into_iter()
        .take(4)
        .map(|m| (m.profile.id.clone(), m.profile.name(), m.score))
        .collect();
    if found.is_empty() {
        let text = lang.t(
            "La carte ne dit pas son modèle. Choisissez-le ci-dessous.",
            "The board does not tell its model. Choose it below.",
        );
        ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
        return;
    }
    ui.label(lang.t("Modèles probables :", "Likely models:"));
    ui.horizontal_wrapped(|ui| {
        for (id, name, score) in found {
            let sure = lang.t("sûr à", "sure at");
            if ui.button(format!("{name} ({sure} {score} %)")).clicked() {
                choose_profile(state, w, &id);
            }
        }
    });
}

/// Online list and web search. Shared with the machine page of the settings.
pub fn web(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let set = !state.settings.catalog_url.trim().is_empty();
    let busy = state.dialogs.assistant.download.is_some();
    ui.horizontal_wrapped(|ui| {
        let label = lang.t(
            "Mettre à jour les profils en ligne",
            "Update the profiles online",
        );
        let button = ui.add_enabled(set && !busy, egui::Button::new(label));
        if button.clicked() {
            let url = state.settings.catalog_url.trim().to_owned();
            let (sender, receiver) = channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                // The window may be gone by then.
                let _ = sender.send(fetch_catalog(&url));
                ctx.request_repaint();
            });
            state.dialogs.assistant.download = Some(receiver);
        }
        if busy {
            ui.spinner();
        }
    });
    if !set {
        let text = lang.t(
            "Indiquez d'abord l'adresse d'une liste dans Réglages du travail > Machine, niveau Tout.",
            "First set the address of a list in Job settings > Machine, level All.",
        );
        ui.weak(text);
    }
    ui.horizontal_wrapped(|ui| {
        let hint = lang.t("matériau (facultatif)", "material (optional)");
        let field = TextEdit::singleline(&mut state.dialogs.assistant.material)
            .hint_text(hint)
            .desired_width(140.0);
        call_it(&ui.add(field), hint);
        let label = lang.t(
            "Chercher des réglages sur les forums / web",
            "Search forums / web for settings",
        );
        if ui.button(label).clicked() {
            let machine = w.profile().map_or_else(
                || "diode laser".to_owned(),
                cb_controller::MachineProfile::name,
            );
            let url = search_url(&machine, &state.dialogs.assistant.material);
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    });
}

/// Takes the downloaded list, if it has arrived.
pub fn receive_catalog(state: &mut State, w: &mut Workspace) {
    let Some(receiver) = &state.dialogs.assistant.download else {
        return;
    };
    let result = match receiver.try_recv() {
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        Ok(result) => Some(result),
    };
    state.dialogs.assistant.download = None;
    match result {
        Some(Ok(catalog)) => {
            let changed = w.catalog.merge(catalog);
            let saved = w
                .catalog
                .to_json()
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    let path = state.folder.file(crate::app::CATALOG_FILE);
                    cb_io::write_atomically(&path, text.as_bytes()).map_err(|e| e.to_string())
                });
            match saved {
                Ok(()) => {
                    let text = state.t("Profils mis à jour :", "Profiles updated:");
                    state.toast(Tone::Good, format!("{text} {changed}"));
                }
                Err(e) => state.toast(Tone::Bad, e),
            }
        }
        Some(Err(e)) => state.problem(&e),
        None => {}
    }
}

fn confirm_start(ctx: &egui::Context, state: &mut State, w: &mut Workspace) {
    let Some(job) = state.dialogs.ready.take() else {
        return;
    };
    let lang = state.lang();
    let mut choice = None;
    let modal = egui::Modal::new(egui::Id::unique("start")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.heading(lang.t("Démarrer le travail ?", "Start the job?"));
        stats_grid(ui, state, &job.stats);
        let warn = |ui: &mut Ui, text: String| {
            ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
        };
        // The checks already tell what the other warnings say.
        let told = !job.issues.is_empty();
        for warning in &job.toolpath.warnings {
            if !told || *warning == Warning::LongerThanTurn {
                warn(ui, warning.explain(lang));
            }
        }
        for issue in job.issues.iter().take(4) {
            warn(ui, issue.kind.explain(lang));
        }
        if told && ui.button(lang.t("Voir et corriger…", "Look and fix…")).clicked() {
            state.dialogs.open(Dialog::Check);
            choice = Some(false);
        }
        if let Some(text) = crate::retouch::summary(state, job.stats.estimated_duration_sec) {
            warn(ui, text);
        }
        if job.options.start == StartMode::CurrentPosition
            && job.options.rotary.is_none()
            && let Some(text) = room_around(&job, lang)
        {
            ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
        }
        if job.options.rotary.is_some() {
            let text = lang.t(
                "Mode rotatif activé : le moteur Y fait tourner l'objet.",
                "Rotary mode is on: the Y motor turns the object.",
            );
            let text = RichText::new(text).color(theme::AMBER);
            ui.add(egui::Label::new(text).wrap());
        }
        ui.separator();
        let text = if w.controller.is_simulated() {
            lang.t(
                "Simulation : aucune machine ne bouge.",
                "Simulation: no machine moves.",
            )
        } else {
            lang.t(
                "Lunettes adaptées au laser, ventilation en marche, extincteur à portée. Restez à côté de la machine jusqu'à la fin.",
                "Goggles made for this laser, ventilation on, extinguisher at hand. Stay next to the machine until the end.",
            )
        };
        ui.add(egui::Label::new(text).wrap());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if strong_button(ui, true, lang.t("Démarrer", "Start")).clicked() {
                choice = Some(true);
            }
            if ui.button(lang.t("Annuler", "Cancel")).clicked() {
                choice = Some(false);
            }
        });
    });
    if modal.should_close() {
        choice = choice.or(Some(false));
    }
    match choice {
        None => state.dialogs.ready = Some(job),
        Some(true) => {
            if unfinished::start(state, w, job.gcode) {
                let name = job.title;
                crate::history::begin(state, w, name.as_deref());
            }
        }
        Some(false) => {}
    }
}

/// Free space that a job started from the head needs.
fn room_around(job: &Job, lang: crate::i18n::Lang) -> Option<String> {
    let work = job.toolpath.work_bounds()?;
    let head = job.options.anchor.point(job.toolpath.placed_bounds()?);
    let mm = |v: f64| v.max(0.0).ceil();
    let (left, right) = (mm(head.x - work.x0), mm(work.x1 - head.x));
    let (front, rear) = (mm(head.y - work.y0), mm(work.y1 - head.y));
    Some(match lang {
        crate::i18n::Lang::Fr => format!(
            "Autour de la tête, il faut {left} mm libres à gauche, {right} à droite, {front} devant et {rear} derrière."
        ),
        crate::i18n::Lang::En => format!(
            "Around the head, the job needs {left} mm at the left, {right} at the right, {front} in front and {rear} behind."
        ),
    })
}

fn unsaved(ctx: &egui::Context, state: &mut State, w: &mut Workspace) {
    let Some(after) = state.after_save.clone() else {
        return;
    };
    let lang = state.lang();
    let running = after == AfterSave::Quit && w.controller.state().is_busy();
    let mut done = false;
    let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
        ui.set_width(380.0);
        if running {
            ui.heading(lang.t("Un travail est en cours", "A job is running"));
            let text = lang.t(
                "Quitter arrête la machine et perd le travail en cours.",
                "Quitting stops the machine and the job is lost.",
            );
            ui.add(egui::Label::new(text).wrap());
        } else {
            ui.heading(lang.t("Enregistrer les modifications ?", "Save the changes?"));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if w.is_modified() && strong_button(ui, true, lang.t("Enregistrer", "Save")).clicked() {
                // The application goes on once the file is written.
                state.ask(Action::Save);
            }
            let label = if running {
                lang.t("Arrêter et quitter", "Stop and quit")
            } else {
                lang.t("Ne pas enregistrer", "Do not save")
            };
            if ui.button(label).clicked() {
                w.saved_revision = w.registry.revision();
                if running {
                    w.controller.disconnect();
                }
                done = true;
            }
            if ui.button(lang.t("Annuler", "Cancel")).clicked() {
                state.after_save = None;
            }
        });
    });
    if modal.should_close() {
        state.after_save = None;
    }
    if done {
        state.resume_after_save();
    }
}

fn recovery(ctx: &egui::Context, state: &mut State, w: &mut Workspace) {
    let Some(project) = state.dialogs.recovery.take() else {
        return;
    };
    let lang = state.lang();
    let mut choice = None;
    egui::Modal::new(egui::Id::unique("recovery")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading(lang.t("Travail non enregistré retrouvé", "Unsaved work found"));
        let text = lang.t(
            "CutBeam s'est fermé sans enregistrer. Voulez-vous reprendre la dernière copie de secours ?",
            "CutBeam closed without saving. Do you want the last backup back?",
        );
        ui.add(egui::Label::new(text).wrap());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if strong_button(ui, true, lang.t("Reprendre", "Restore")).clicked() {
                choice = Some(true);
            }
            if ui.button(lang.t("Ignorer", "Discard")).clicked() {
                choice = Some(false);
            }
        });
    });
    match choice {
        None => state.dialogs.recovery = Some(project),
        Some(restore) => {
            if restore {
                w.replace_project(*project, None);
                // Still not saved anywhere the user chose.
                w.saved_revision = u64::MAX;
                state.zoom_to_fit = true;
            }
            // Missing is fine: there is nothing left to remove.
            let _ = std::fs::remove_file(state.folder.file(crate::app::BACKUP_FILE));
        }
    }
}

fn about(ui: &mut Ui, state: &State) {
    let lang = state.lang();
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(56.0, 56.0), egui::Sense::hover());
        cb_brand::logo::paint_logo(ui.painter(), rect);
        ui.vertical(|ui| {
            ui.heading("CutBeam");
            ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
            ui.label(lang.t("Licence MIT ou Apache-2.0", "MIT or Apache-2.0 license"));
        });
    });
    let text = lang.t(
        "Préparation et pilotage de gravure et de découpe laser. Logiciel libre, fourni sans garantie : vérifiez toujours un travail avant de le lancer.",
        "Prepares and runs laser engraving and cutting. Free software, without warranty: always check a job before you run it.",
    );
    ui.add(egui::Label::new(text).wrap());
    let text = lang.t(
        "Les marques de machines citées appartiennent à leurs propriétaires. CutBeam n'est lié à aucun fabricant.",
        "Machine brands belong to their owners. CutBeam is not affiliated with any maker.",
    );
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}
