//! The step where the machine works: moving the head at the left, the job at
//! the right, and the bed in between.

use crate::actions::{Action, Dialog, Tool};
use crate::bars::{anchor_picker, compute, state_color};
use crate::i18n::{Lang, state_name};
use crate::icons::{Icon, paint};
use crate::jobs::Purpose;
use crate::machine_panels::{
    choose_profile, connect, console, frame, port_combo, profile_picker, report, simulate,
};
use crate::state::{State, Tone};
use crate::theme;
use crate::tune::{self, point_name};
use crate::widgets::{self, Number, length, number};
use crate::{canvas, estimate, unfinished};
use cb_cam::StartMode;
use cb_controller::ControllerState;
use cb_core::kurbo::Point;
use cb_mcp::Workspace;
use eframe::egui::{
    self, Align2, Color32, FontId, Frame, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    vec2,
};

pub fn show(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    estimate::refresh(&ui.ctx().clone(), state, w);
    let side = Frame::new()
        .fill(theme::PANEL)
        .inner_margin(Margin::symmetric(12, 10));
    let width = if ui.available_width() < 1150.0 {
        306.0
    } else {
        322.0
    };
    egui::Panel::left("run-head")
        .resizable(false)
        .exact_size(width)
        .frame(side)
        .show(ui, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| head(ui, state, w));
        });
    egui::Panel::right("run-job")
        .resizable(false)
        .exact_size(width)
        .frame(side)
        .show(ui, |ui| {
            // The console takes what is left, when there is enough.
            let room = ui.available_height() - 560.0;
            if room > 90.0 {
                egui::Panel::bottom("run-console")
                    .resizable(false)
                    .exact_size(room.min(300.0))
                    .frame(Frame::NONE)
                    .show(ui, |ui| console(ui, state, w));
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    job(ui, state, w);
                    if room <= 90.0 {
                        ui.separator();
                        ui.allocate_ui(vec2(ui.available_width(), 170.0), |ui| {
                            ui.set_max_height(170.0);
                            console(ui, state, w);
                        });
                    }
                });
        });
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::BACKGROUND))
        .show(ui, |ui| canvas::show(ui, state, w));
}

fn title(ui: &mut Ui, icon: Icon, text: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        paint(ui.painter(), rect, icon, theme::TEXT, theme::CYAN_BRIGHT);
        ui.label(RichText::new(text).size(15.0).strong());
    });
}

/// Button as wide as the column, or as its share of it.
fn wide(ui: &mut Ui, text: &str, height: f32, width: f32, enabled: bool) -> bool {
    let size = vec2(width, height);
    widgets::large(ui, enabled, size, egui::Button::new(text)).clicked()
}

fn colored(ui: &mut Ui, text: &str, size: egui::Vec2, fill: Color32, enabled: bool) -> bool {
    let label = RichText::new(text)
        .size(15.0)
        .strong()
        .color(Color32::WHITE);
    let button = egui::Button::new(label).fill(fill);
    widgets::large(ui, enabled, size, button).clicked()
}

fn head(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    title(
        ui,
        Icon::MoveLaser,
        lang.t("Position de la tête", "Head position"),
    );
    let options = w.job_options(None);
    let position = w
        .controller
        .position()
        .map(|[x, y]| options.to_bed(Point::new(x, y)));
    let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    ui.horizontal(|ui| {
        for (axis, value) in [("X", position.map(|p| p.x)), ("Y", position.map(|p| p.y))] {
            let (rect, _) = ui.allocate_exact_size(vec2(half, 34.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 3.0, theme::FIELD);
            let font = FontId::proportional(17.0);
            painter.text(
                rect.left_center() + vec2(9.0, 0.0),
                Align2::LEFT_CENTER,
                axis,
                font.clone(),
                theme::MUTED,
            );
            let shown = value.map_or_else(
                || "–".to_owned(),
                |v| format!("{:.*}", unit.decimals(), unit.show(v)),
            );
            painter.text(
                rect.right_center() - vec2(9.0, 0.0),
                Align2::RIGHT_CENTER,
                shown,
                font,
                theme::TEXT,
            );
        }
    });
    let ready = matches!(
        w.controller.state(),
        ControllerState::Idle | ControllerState::Jogging
    );
    if !ready && !w.controller.state().is_busy() {
        let text = lang.t(
            "Connectez la machine, à droite, pour bouger la tête.",
            "Connect the machine, at the right, to move the head.",
        );
        ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
    }
    ui.add_space(4.0);
    let rotary = w.settings.rotary.enabled;
    let go = pad(ui, lang, ready, !rotary);
    let (sx, sy) = options.axis_signs();
    let step = state.settings.jog_step_mm;
    let speed = state
        .settings
        .jog_speed_mm_min
        .min(w.settings.max_speed_mm_min);
    let result = match go {
        Some((0.0, 0.0)) => w.controller.home(),
        Some((x, y)) => {
            let (dx, dy) = (x * step * sx, y * step * sy * options.y_scale());
            w.controller.jog_by(dx, dy, speed)
        }
        None => Ok(()),
    };
    report(state, result);
    distance(ui, state);
    ui.horizontal(|ui| {
        let name = lang.t("Vitesse", "Speed");
        ui.label(name);
        let look = Number {
            range: 1.0..=w.settings.max_speed_mm_min,
            speed: 20.0,
            decimals: 0,
            suffix: " mm/min",
        };
        number(ui, &mut state.settings.jog_speed_mm_min, look, name);
    });
    let full = ui.available_width();
    let picking = state.tool == Tool::MoveLaser;
    let name = lang.t(
        "Cliquer sur le plateau pour y aller",
        "Click the bed to go there",
    );
    let button = egui::Button::new(name).selected(picking);
    let can = ready && !rotary;
    if widgets::large(ui, can, vec2(full, 30.0), button).clicked() {
        state.choose_tool(if picking {
            Tool::Select
        } else {
            Tool::MoveLaser
        });
    }
    let target = state
        .selection_bounds(w)
        .or_else(|| w.project.bounds(&[]))
        .map(|b| {
            let anchor = cb_cam::Anchor {
                x: w.settings.anchor.x,
                y: w.settings.anchor.y,
            };
            anchor.point(b)
        });
    let name = lang.t("Aller au dessin", "Go to the drawing");
    let can = ready && !rotary && target.is_some();
    if wide(ui, name, 30.0, full, can)
        && let Some(target) = target
    {
        canvas::move_head_to(state, w, target);
    }
    aim(ui, state, w, half);
    ui.separator();
    start(ui, state, w, half);
}

fn aim(ui: &mut Ui, state: &mut State, w: &mut Workspace, half: f32) {
    let lang = state.lang();
    let idle = *w.controller.state() == ControllerState::Idle;
    ui.horizontal(|ui| {
        let hint = lang.t(
            "Allume le laser à 1 % pour viser. S'éteint au prochain mouvement ou après 30 s. Portez vos lunettes.",
            "Lights the laser at 1 % to aim. Turns off at the next move or after 30 s. Wear your goggles.",
        );
        let name = lang.t("Point visible 1 %", "Visible dot 1 %");
        let button = egui::Button::new(name).min_size(vec2(half, 28.0));
        if ui.add_enabled(idle, button).on_hover_text(hint).clicked() {
            let result = w.controller.aim(1.0, w.settings.s_max);
            report(state, result);
        }
        if wide(ui, lang.t("Éteindre", "Turn off"), 28.0, half, idle) {
            let result = w.controller.aim(0.0, w.settings.s_max);
            report(state, result);
        }
    });
}

fn distance(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let unit = state.unit();
    let name = lang.t("Distance à chaque clic", "Distance of each click");
    ui.horizontal(|ui| {
        ui.label(name);
        let step = &mut state.settings.jog_step_mm;
        length(ui, unit, step, 0.01..=1000.0, name);
        ui.weak(unit.name());
    });
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let width = (ui.available_width() - 3.0 * gap) / 4.0;
        for preset in [0.1, 1.0, 10.0, 50.0] {
            let value = unit.read(preset);
            let active = (state.settings.jog_step_mm - value).abs() < 1e-9;
            let button = egui::Button::new(preset.to_string())
                .selected(active)
                .min_size(vec2(width, 28.0));
            if ui.add(button).clicked() {
                state.settings.jog_step_mm = value;
            }
        }
    });
}

/// Where the job will be burnt.
fn start(ui: &mut Ui, state: &mut State, w: &mut Workspace, half: f32) {
    let lang = state.lang();
    title(
        ui,
        Icon::BedCenter,
        lang.t("Départ du travail", "Start of the job"),
    );
    let rotary = w.settings.rotary.enabled;
    if rotary {
        let diameter = state.unit().show(w.settings.rotary.object_diameter_mm);
        let text = lang.t("Rotatif, Ø", "Rotary, Ø");
        let text = format!("{text} {diameter:.1} {}…", state.unit().name());
        if ui.button(RichText::new(text).color(theme::AMBER)).clicked() {
            state.ask(Action::Show(Dialog::Rotary));
        }
    } else {
        ui.horizontal(|ui| {
            for (mode, fr, en) in [
                (StartMode::Absolute, "Comme dessiné", "As drawn"),
                (
                    StartMode::CurrentPosition,
                    "Depuis la tête",
                    "From the head",
                ),
            ] {
                let button = egui::Button::new(lang.t(fr, en))
                    .selected(w.settings.start == mode)
                    .min_size(vec2(half, 30.0));
                if ui.add(button).clicked() {
                    w.settings.start = mode;
                }
            }
        });
    }
    let from_head = rotary || w.settings.start == StartMode::CurrentPosition;
    let text = if from_head {
        lang.t(
            "Le travail part de la tête. Choisissez le point du dessin placé sous elle :",
            "The job starts at the head. Choose the point of the drawing under it:",
        )
    } else {
        lang.t(
            "Le travail se fait à la place exacte du dessin. Faites d'abord la prise d'origine.",
            "The job is done at the exact place of the drawing. Home the machine first.",
        )
    };
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
    if from_head {
        ui.horizontal(|ui| {
            let mut anchor = (w.settings.anchor.x, w.settings.anchor.y);
            let hint = lang.t(
                "Point du dessin placé sous la tête",
                "Point of the drawing placed under the head",
            );
            anchor_picker(ui, &mut anchor, hint, 84.0);
            (w.settings.anchor.x, w.settings.anchor.y) = anchor;
            ui.strong(point_name(anchor, lang));
        });
        if !rotary && leaves_the_bed(state, w) {
            let text = lang.t(
                "Depuis cette place, le travail sortira du plateau (cadre orange).",
                "From this place, the job will leave the bed (orange frame).",
            );
            ui.add(egui::Label::new(RichText::new(text).color(theme::RED)).wrap());
        }
    }
}

/// True when the job, started where the head is, does not fit.
fn leaves_the_bed(state: &State, w: &Workspace) -> bool {
    canvas::job_box(state, w).is_some_and(|area| {
        let bed = w.project.bed.rect().inflate(0.01, 0.01);
        !bed.contains_rect(area)
    })
}

/// Arrows around a home button. Gives the direction asked, zero for home.
fn pad(ui: &mut Ui, lang: Lang, ready: bool, can_home: bool) -> Option<(f64, f64)> {
    let home = lang.t("Origine", "Home");
    let keys = [
        [None, Some((Icon::Up, "Y+", (0.0, 1.0))), None],
        [
            Some((Icon::Left, "X-", (-1.0, 0.0))),
            Some((Icon::Home, home, (0.0, 0.0))),
            Some((Icon::Right, "X+", (1.0, 0.0))),
        ],
        [None, Some((Icon::Down, "Y-", (0.0, -1.0))), None],
    ];
    const KEY: f32 = 60.0;
    const GAP: f32 = 6.0;
    let mut go = None;
    let size = 3.0 * KEY + 2.0 * GAP;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
    let corner = area.center_top() - vec2(size / 2.0, 0.0);
    for (y, line) in keys.into_iter().enumerate() {
        for (x, key) in line.into_iter().enumerate() {
            let Some((icon, name, direction)) = key else {
                continue;
            };
            let at = corner + vec2(x as f32, y as f32) * (KEY + GAP);
            let rect = Rect::from_min_size(at, vec2(KEY, KEY));
            let enabled = ready && (direction != (0.0, 0.0) || can_home);
            let sense = if enabled {
                Sense::click()
            } else {
                Sense::hover()
            };
            let response = ui.interact(rect, ui.scope_id().with(name), sense);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
            let fill = if enabled && response.is_pointer_button_down_on() {
                theme::CYAN
            } else if enabled && response.hovered() {
                theme::HOVER
            } else {
                theme::RAISED
            };
            let ink = if enabled {
                theme::TEXT
            } else {
                theme::DISABLED
            };
            let edge = if response.has_focus() {
                theme::CYAN_BRIGHT
            } else {
                theme::BORDER
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                theme::ROUNDING,
                fill,
                Stroke::new(1.0, edge),
                egui::StrokeKind::Inside,
            );
            let place = Rect::from_center_size(rect.center() - vec2(0.0, 8.0), vec2(24.0, 24.0));
            let accent = if enabled { theme::CYAN_BRIGHT } else { ink };
            paint(painter, place, icon, ink, accent);
            painter.text(
                rect.center() + vec2(0.0, 18.0),
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(12.0),
                ink,
            );
            if response.clicked() {
                go = Some(direction);
            }
        }
    }
    go
}

fn job(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let machine = w.controller.state().clone();
    ui.horizontal(|ui| {
        let color = state_color(&machine);
        widgets::dot(ui, color);
        let text = RichText::new(state_name(&machine, lang)).color(color);
        ui.label(text.size(15.0).strong());
        if let Some(info) = w.controller.firmware() {
            ui.weak(info.kind.label());
        }
    });
    if let Some(id) = profile_picker(ui, w, "run", lang.t("Choisir…", "Choose…")) {
        choose_profile(state, w, &id);
    }
    ui.horizontal_wrapped(|ui| link(ui, state, w));
    ui.separator();
    unfinished::banner(ui, state);
    title(ui, Icon::Eye, lang.t("Avant de lancer", "Before you start"));
    tune::numbers(ui, state);
    let label = lang.t("Seulement la sélection", "Selection only");
    ui.checkbox(&mut state.job.selection_only, label);
    let full = ui.available_width();
    let half = (full - ui.spacing().item_spacing.x) / 2.0;
    let ready = machine == ControllerState::Idle && !state.job.is_busy();
    ui.horizontal(|ui| {
        let hint = lang.t(
            "Fait le tour du travail, laser éteint",
            "Goes around the job, laser off",
        );
        let button = egui::Button::new(lang.t("Cadrer", "Frame")).min_size(vec2(half, 34.0));
        if ui.add_enabled(ready, button).on_hover_text(hint).clicked() {
            frame(state, w);
        }
        let name = lang.t("Voir la simulation", "See the simulation");
        if wide(ui, name, 34.0, half, true) {
            state.ask(Action::Show(Dialog::Preview));
        }
    });
    let name = lang.t("Enregistrer le G-code…", "Save the G-code…");
    if wide(ui, name, 28.0, full, !state.job.is_busy()) {
        state.ask(Action::ExportGcode);
    }
    ui.add_space(4.0);
    match machine {
        ControllerState::Paused => {
            let name = lang.t("Reprendre", "Resume");
            if colored(ui, name, vec2(full, 48.0), theme::GREEN, true) {
                let result = w.controller.resume();
                report(state, result);
            }
        }
        _ => {
            let name = lang.t("Démarrer", "Start");
            if colored(ui, name, vec2(full, 48.0), theme::GREEN, ready) {
                compute(state, w, Purpose::Start);
            }
        }
    }
    ui.horizontal(|ui| {
        let running = machine == ControllerState::Running;
        if wide(ui, "Pause", 36.0, half, running) {
            let result = w.controller.pause();
            report(state, result);
        }
        let name = lang.t("Arrêter", "Stop");
        let on = machine.is_connected();
        if colored(ui, name, vec2(half, 36.0), theme::RED, on) {
            let result = w.controller.stop();
            report(state, result);
        }
    });
    if matches!(machine, ControllerState::Running | ControllerState::Paused) {
        let part = w.controller.progress().fraction();
        ui.add(egui::ProgressBar::new(part).show_percentage());
    }
    if let ControllerState::Alarm(code) = &machine {
        alarm(ui, state, w, code);
    }
}

fn alarm(ui: &mut Ui, state: &mut State, w: &mut Workspace, code: &str) {
    let lang = state.lang();
    let text = cb_controller::protocol::alarm_text(code).map_or(
        lang.t(
            "La machine est bloquée. Faites la prise d'origine, ou déverrouillez si vous connaissez sa position.",
            "The machine is locked. Home it, or unlock it if you know where it is.",
        ),
        |(fr, en)| lang.t(fr, en),
    );
    ui.add(egui::Label::new(RichText::new(text).color(theme::RED)).wrap());
    ui.horizontal(|ui| {
        if ui.button(lang.t("Déverrouiller", "Unlock")).clicked() {
            let result = w.controller.unlock();
            report(state, result);
        }
        let home = egui::Button::new(lang.t("Prise d'origine", "Home the machine"));
        // The rotary would turn without ever finding a switch.
        if ui.add_enabled(!w.settings.rotary.enabled, home).clicked() {
            let result = w.controller.home();
            report(state, result);
        }
    });
}

fn link(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    if *w.controller.state() != ControllerState::Disconnected {
        if ui.button(lang.t("Déconnecter", "Disconnect")).clicked() {
            w.controller.disconnect();
        }
        return;
    }
    port_combo(ui, state);
    let some = !state.settings.port_name.is_empty();
    let button = egui::Button::new(lang.t("Connecter", "Connect"));
    if ui.add_enabled(some, button).clicked() {
        connect(state, w);
    }
    let hint = lang.t(
        "Essayer sans machine : rien ne bouge, rien ne brûle",
        "Try without a machine: nothing moves, nothing burns",
    );
    if ui
        .button(lang.t("Simuler", "Simulate"))
        .on_hover_text(hint)
        .clicked()
    {
        simulate(w);
        let text = lang.t("Machine simulée connectée", "Simulated machine connected");
        state.toast(Tone::Good, text);
    }
}
