//! Panels about the machine: laser, materials, moves and console.

use crate::actions::{Action, Dialog};
use crate::bars::{anchor_picker, compute, labelled, state_color};
use crate::i18n::{Lang, state_name};
use crate::icons::{Icon, IconButton};
use crate::jobs::{Purpose, duration_text};
use crate::settings::Unit;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{self, Number, call_it, combo, form, length, number, row};
use cb_cam::{LayerOrder, StartMode, frame_gcode};
use cb_controller::{Confidence, ControllerState, Direction, MaterialSetting, Operation};
use cb_core::kurbo::Point;
use cb_core::{Command, CutLayer, CutMode};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{self, Color32, RichText, ScrollArea, TextEdit, Ui, vec2};

/// Shows the error of a request to the machine, if any.
fn report(state: &mut State, result: Result<(), cb_controller::ControllerError>) {
    if let Err(e) = result {
        state.problem(&e);
    }
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

/// Brand and model menus. Returns the chosen profile.
pub fn profile_picker(ui: &mut Ui, w: &Workspace, id: &str, any: &str) -> Option<String> {
    let current = w.profile();
    let mut picked = None;
    let brand_id = ui.scope_id().with((id, "brand"));
    let brand = ui
        .data(|d| d.get_temp::<String>(brand_id))
        .or_else(|| current.map(|p| p.brand.clone()));
    let of_brand = |p: &&cb_controller::MachineProfile| Some(&p.brand) == brand.as_ref();
    ui.horizontal(|ui| {
        combo(
            ui,
            (id, "brand"),
            "Marque / Brand",
            100.0,
            brand.clone().unwrap_or_else(|| any.to_owned()),
            |ui| {
                for name in w.catalog.brands() {
                    let active = brand.as_deref() == Some(name);
                    if ui.selectable_label(active, name).clicked() {
                        ui.data_mut(|d| d.insert_temp(brand_id, name.to_owned()));
                    }
                }
            },
        );
        let model = current
            .filter(of_brand)
            .map_or_else(|| any.to_owned(), |p| p.model.clone());
        combo(ui, (id, "model"), "Modèle / Model", 150.0, model, |ui| {
            for p in w.catalog.profiles.iter().filter(of_brand) {
                let active = current.is_some_and(|c| c.id == p.id);
                if ui.selectable_label(active, &p.model).clicked() {
                    picked = Some(p.id.clone());
                }
            }
        });
    });
    if picked.is_some() {
        // The menus follow the project again.
        ui.data_mut(|d| d.remove::<String>(brand_id));
    }
    picked
}

pub fn choose_profile(state: &mut State, w: &mut Workspace, id: &str) {
    match w.apply_profile(id) {
        Ok(()) => {
            state.settings.machine = Some(id.to_owned());
            state.zoom_to_fit = true;
        }
        Err(e) => state.toast(Tone::Bad, e),
    }
}

/// How much the numbers of the current profile can be trusted.
pub fn confidence_note(ui: &mut Ui, state: &State, w: &Workspace) {
    let Some(profile) = w.profile() else {
        return;
    };
    let lang = state.lang();
    if profile.confidence == Confidence::Estimated {
        let text = lang.t(
            "Profil en partie estimé : vérifiez les valeurs sur la machine.",
            "Partly estimated profile: check the values on the machine.",
        );
        ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
    }
    let text = match lang {
        Lang::Fr => &profile.note_fr,
        Lang::En => &profile.note_en,
    };
    if let Some(text) = text {
        note(ui, text);
    }
}

pub fn laser(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    if let Some(id) = profile_picker(ui, w, "laser", lang.t("Choisir…", "Choose…")) {
        choose_profile(state, w, &id);
    }
    let label = lang.t("Assistant réglages machine", "Machine setup assistant");
    if labelled(ui, Icon::Wizard, label, false).clicked() {
        state.ask(Action::Show(Dialog::MachineAssistant));
    }
    ui.separator();
    connection(ui, state, w);
    ui.separator();
    crate::unfinished::banner(ui, state);
    job_buttons(ui, state, w);
    ui.separator();
    job_options(ui, state, w);
}

fn job_buttons(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let machine = w.controller.state().clone();
    let ready = machine == ControllerState::Idle && !state.job.is_busy();
    ui.horizontal_wrapped(|ui| {
        match machine {
            ControllerState::Paused => {
                if widgets::strong_button(ui, true, lang.t("Reprendre", "Resume")).clicked() {
                    let result = w.controller.resume();
                    report(state, result);
                }
            }
            ControllerState::Running => {
                if ui.button("Pause").clicked() {
                    let result = w.controller.pause();
                    report(state, result);
                }
            }
            _ => {
                if widgets::strong_button(ui, ready, lang.t("Démarrer", "Start")).clicked() {
                    compute(state, w, Purpose::Start);
                }
            }
        }
        let text = RichText::new(lang.t("Arrêter", "Stop")).color(Color32::WHITE);
        let stop = egui::Button::new(text).fill(theme::RED);
        if ui.add_enabled(machine.is_connected(), stop).clicked() {
            let result = w.controller.stop();
            report(state, result);
        }
        let frame_button = egui::Button::new(lang.t("Cadrer", "Frame"));
        let hint = lang.t(
            "Fait le tour du travail, laser éteint",
            "Goes around the job, laser off",
        );
        if ui
            .add_enabled(ready, frame_button)
            .on_hover_text(hint)
            .clicked()
        {
            frame(state, w);
        }
        // The rotary would turn without ever finding a switch.
        let can_home =
            (ready || matches!(machine, ControllerState::Alarm(_))) && !w.settings.rotary.enabled;
        let home = egui::Button::new(lang.t("Origine", "Home"));
        if ui.add_enabled(can_home, home).clicked() {
            let result = w.controller.home();
            report(state, result);
        }
    });
    if matches!(machine, ControllerState::Running | ControllerState::Paused) {
        let progress = w.controller.progress();
        ui.add(egui::ProgressBar::new(progress.fraction()).show_percentage());
    }
    if let ControllerState::Alarm(code) = &machine {
        let text = cb_controller::protocol::alarm_text(code).map_or(
            lang.t(
                "La machine est bloquée. Faites la prise d'origine, ou déverrouillez si vous connaissez sa position.",
                "The machine is locked. Home it, or unlock it if you know where it is.",
            ),
            |(fr, en)| lang.t(fr, en),
        );
        ui.add(egui::Label::new(RichText::new(text).color(theme::RED)).wrap());
        if ui.button(lang.t("Déverrouiller", "Unlock")).clicked() {
            let result = w.controller.unlock();
            report(state, result);
        }
    }
}

fn connection(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let connected = *w.controller.state() != ControllerState::Disconnected;
    ui.horizontal(|ui| {
        let color = state_color(w.controller.state());
        widgets::dot(ui, color);
        ui.colored_label(color, state_name(w.controller.state(), lang));
        if let Some(info) = w.controller.firmware() {
            ui.weak(info.kind.label());
        }
    });
    ui.horizontal_wrapped(|ui| {
        if connected {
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
        if ui.button(lang.t("Simuler", "Simulate")).clicked() {
            simulate(w);
        }
    });
}

pub fn port_combo(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let shown = if state.settings.port_name.is_empty() {
        "Port…".to_owned()
    } else {
        state.settings.port_name.clone()
    };
    let response = combo(ui, "port", "Port", 90.0, shown, |ui| {
        for port in &state.dialogs.ports {
            let text = format!("{}  {}", port.name, port.description());
            let name = &mut state.settings.port_name;
            ui.selectable_value(name, port.name.clone(), text);
        }
        if state.dialogs.ports.is_empty() {
            ui.weak(lang.t("Aucun port série trouvé", "No serial port found"));
        }
    });
    if response.response.clicked() {
        state.dialogs.ports = cb_controller::list_ports();
    }
}

pub fn connect(state: &mut State, w: &mut Workspace) {
    let result = w.controller.connect(
        &state.settings.port_name,
        w.settings.baud_rate,
        w.settings.firmware,
    );
    if result.is_ok() {
        state.dialogs.assistant.greet = true;
    }
    report(state, result);
}

pub fn simulate(w: &mut Workspace) {
    let simulator = cb_controller::Simulator::new(
        w.project.bed.width_mm,
        w.project.bed.height_mm,
        w.settings.max_speed_mm_min,
    );
    w.controller.connect_simulator(simulator);
}

fn frame(state: &mut State, w: &mut Workspace) {
    let only = state.job.selection_only && !state.selection.is_empty();
    let shapes: Vec<_> = w
        .project
        .shapes()
        .iter()
        .filter(|s| !only || state.selection.contains(&s.id))
        .filter(|s| w.project.layer(s.layer).is_some_and(CutLayer::is_burned))
        .map(AsRef::as_ref)
        .collect();
    let Some(bounds) = cb_core::shape::bounds_of(shapes) else {
        return state.problem(&cb_cam::CamError::NothingToBurn);
    };
    let speed = state
        .settings
        .jog_speed_mm_min
        .min(w.settings.max_speed_mm_min);
    match frame_gcode(bounds, speed, &w.job_options(None)) {
        Ok(gcode) => {
            let result = w.controller.start_job(&gcode);
            report(state, result);
        }
        Err(e) => state.problem(&e),
    }
}

fn job_options(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let start_name = |mode| match mode {
        StartMode::Absolute => lang.t("Position du dessin", "Drawing position"),
        StartMode::CurrentPosition => lang.t("Position de la tête", "Head position"),
    };
    let order_name = |order| match order {
        LayerOrder::EngraveFirst => lang.t("Gravures d'abord", "Engrave first"),
        LayerOrder::ByNumber => lang.t("Par numéro", "By number"),
    };
    let rotary = w.settings.rotary.enabled;
    if rotary {
        let diameter = state.unit().show(w.settings.rotary.object_diameter_mm);
        let text = lang.t("Rotatif, Ø", "Rotary, Ø");
        let text = format!("{text} {diameter:.1} {}…", state.unit().name());
        let button = egui::Button::new(RichText::new(text).color(theme::AMBER));
        if ui.add(button).clicked() {
            state.ask(Action::Show(Dialog::Rotary));
        }
    }
    form("job").show(ui, |ui| {
        row(ui, lang.t("Départ", "Start from"), |ui| {
            if rotary {
                ui.label(start_name(StartMode::CurrentPosition));
                return;
            }
            let shown = start_name(w.settings.start);
            let name = lang.t("Départ", "Start from");
            combo(ui, "start", name, 150.0, shown, |ui| {
                for mode in [StartMode::Absolute, StartMode::CurrentPosition] {
                    ui.selectable_value(&mut w.settings.start, mode, start_name(mode));
                }
            });
        });
        if rotary || w.settings.start == StartMode::CurrentPosition {
            row(ui, lang.t("Sous la tête", "Under the head"), |ui| {
                let mut anchor = (w.settings.anchor.x, w.settings.anchor.y);
                let hint = lang.t(
                    "Point du dessin placé sous la tête",
                    "Point of the drawing placed under the head",
                );
                anchor_picker(ui, &mut anchor, hint);
                (w.settings.anchor.x, w.settings.anchor.y) = anchor;
            });
        }
        row(ui, lang.t("Ordre", "Order"), |ui| {
            let shown = order_name(w.settings.order);
            let name = lang.t("Ordre", "Order");
            combo(ui, "order", name, 150.0, shown, |ui| {
                for order in [LayerOrder::EngraveFirst, LayerOrder::ByNumber] {
                    ui.selectable_value(&mut w.settings.order, order, order_name(order));
                }
            });
        });
    });
    ui.checkbox(
        &mut state.job.selection_only,
        lang.t("Seulement la sélection", "Selection only"),
    );
    ui.checkbox(
        &mut w.settings.return_home,
        lang.t(
            "Revenir au départ à la fin",
            "Go back to the start at the end",
        ),
    );
}

fn material_text(m: &MaterialSetting, lang: Lang) -> String {
    let passes = match (m.passes, lang) {
        (1, Lang::Fr) => "passe",
        (1, Lang::En) => "pass",
        _ => "passes",
    };
    let air = if m.air_assist {
        lang.t(", avec air", ", with air")
    } else {
        ""
    };
    format!(
        "{:.0} mm/min, {:.0} %, {} {passes}{air}",
        m.speed_mm_min, m.power_pct, m.passes
    )
}

pub fn materials(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    ui.horizontal(|ui| {
        ui.label(lang.t("Appliquer au calque", "Apply to layer"));
        let mut id = state.layer;
        if widgets::layer_combo(ui, "material-layer", &mut id) {
            state.layer = id;
        }
    });
    let layer = w.project.layer(state.layer).cloned();
    let can_apply = layer.as_ref().is_some_and(|l| !l.is_guide_layer());
    let own = state.settings.materials.clone();
    let shared = w.profile().map(|p| p.materials.clone()).unwrap_or_default();
    if shared.is_empty() && own.is_empty() {
        note(
            ui,
            lang.t(
                "Choisissez une machine dans l'onglet Laser pour voir ses réglages.",
                "Choose a machine in the Laser tab to see its settings.",
            ),
        );
    }
    let mut apply: Option<MaterialSetting> = None;
    let mut remove = None;
    for (list, mine) in [(&own, true), (&shared, false)] {
        for (index, m) in list.iter().enumerate() {
            ui.push_id((mine, index), |ui| {
                ui.horizontal(|ui| {
                    let button = egui::Button::new(lang.t("Appliquer", "Apply"));
                    if ui.add_enabled(can_apply, button).clicked() {
                        apply = Some(m.clone());
                    }
                    let trash = lang.t("Supprimer", "Delete");
                    if mine
                        && IconButton::new(Icon::Trash, trash)
                            .size(20.0)
                            .show(ui)
                            .clicked()
                    {
                        remove = Some(index);
                    }
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(lang.t(&m.name_fr, &m.name_en)).wrap());
                        note(ui, &material_text(m, lang));
                    });
                });
            });
            ui.separator();
        }
    }
    if let (Some(m), Some(layer)) = (apply, &layer) {
        let layer = layer_for_material(layer, &m);
        state.run(w, Command::UpdateLayer { layer });
    }
    if let Some(index) = remove {
        state.settings.materials.remove(index);
    }
    ui.horizontal(|ui| {
        let hint = lang.t("Nom du réglage", "Setting name");
        let field = TextEdit::singleline(&mut state.dialogs.material_name)
            .hint_text(hint)
            .desired_width(120.0);
        call_it(&ui.add(field), hint);
        let name = state.dialogs.material_name.trim().to_owned();
        let button = egui::Button::new(lang.t("Garder ce calque", "Keep this layer"));
        if let Some(layer) = &layer
            && ui
                .add_enabled(!name.is_empty() && can_apply, button)
                .clicked()
        {
            state.settings.materials.push(own_material(layer, name));
            state.dialogs.material_name.clear();
        }
    });
    note(
        ui,
        lang.t(
            "Ce sont des points de départ : faites un test de matériau. Ne passez jamais de PVC ni de vinyle au laser, ils dégagent du chlore.",
            "These are starting points: run a material test. Never laser PVC or vinyl, they give off chlorine.",
        ),
    );
}

fn own_material(layer: &CutLayer, name: String) -> MaterialSetting {
    MaterialSetting {
        material: "custom".into(),
        name_fr: name.clone(),
        name_en: name,
        operation: if layer.mode == CutMode::Line {
            Operation::Cut
        } else {
            Operation::Engrave
        },
        thickness_mm: None,
        speed_mm_min: layer.speed_mm_per_min,
        power_pct: layer.max_power_pct,
        passes: layer.passes,
        interval_mm: layer.interval_mm,
        air_assist: layer.air_assist,
    }
}

pub fn moves(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let options = w.job_options(None);
    let position = w
        .controller
        .position()
        .map(|[x, y]| options.to_bed(Point::new(x, y)));
    let show = |v: f64| format!("{:.*}", unit.decimals(), unit.show(v));
    ui.label(position.map_or_else(
        || lang.t("Position inconnue", "Position unknown").to_owned(),
        |p| format!("X {}   Y {} {}", show(p.x), show(p.y), unit.name()),
    ));
    let ready = matches!(
        w.controller.state(),
        ControllerState::Idle | ControllerState::Jogging
    );
    let go = ui.add_enabled_ui(ready, |ui| jog_pad(ui, lang)).inner;
    let (sx, sy) = options.axis_signs();
    let step = state.settings.jog_step_mm;
    let speed = state
        .settings
        .jog_speed_mm_min
        .min(w.settings.max_speed_mm_min);
    let result = match go {
        Some((0.0, 0.0)) if w.settings.rotary.enabled => {
            let text = lang.t(
                "Prise d'origine bloquée : le rotatif tournerait sans fin.",
                "Homing is blocked: the rotary would turn without end.",
            );
            state.toast(Tone::Bad, text);
            Ok(())
        }
        Some((0.0, 0.0)) => w.controller.home(),
        Some((x, y)) => {
            let (dx, dy) = (x * step * sx, y * step * sy * options.y_scale());
            w.controller.jog_by(dx, dy, speed)
        }
        None => Ok(()),
    };
    report(state, result);
    form("jog-options").show(ui, |ui| {
        let name = lang.t("Pas", "Step");
        row(ui, name, |ui| {
            length(
                ui,
                unit,
                &mut state.settings.jog_step_mm,
                0.01..=1000.0,
                name,
            );
            for preset in [0.1, 1.0, 10.0, 50.0] {
                if ui.small_button(format!("{preset}")).clicked() {
                    state.settings.jog_step_mm = unit.read(preset);
                }
            }
        });
        let name = lang.t("Vitesse", "Speed");
        row(ui, name, |ui| {
            let look = Number {
                range: 1.0..=w.settings.max_speed_mm_min,
                speed: 20.0,
                decimals: 0,
                suffix: " mm/min",
            };
            number(ui, &mut state.settings.jog_speed_mm_min, look, name);
        });
    });
    ui.horizontal_wrapped(|ui| {
        let bounds = state.selection_bounds(w);
        let button = egui::Button::new(lang.t("Aller à la sélection", "Go to the selection"));
        if ui.add_enabled(ready && bounds.is_some(), button).clicked()
            && let Some(b) = bounds
        {
            let target = state.anchor_point(b);
            crate::canvas::move_head_to(state, w, target);
        }
        let idle = *w.controller.state() == ControllerState::Idle;
        let button = egui::Button::new(lang.t("Point visible 1 %", "Visible dot 1 %"));
        let hint = lang.t(
            "Allume le laser à 1 % pour viser. S'éteint au prochain mouvement ou après 30 s. Portez vos lunettes.",
            "Lights the laser at 1 % to aim. Turns off at the next move or after 30 s. Wear your goggles.",
        );
        if ui.add_enabled(idle, button).on_hover_text(hint).clicked() {
            let result = w.controller.aim(1.0, w.settings.s_max);
            report(state, result);
        }
        let button = egui::Button::new(lang.t("Éteindre", "Turn off"));
        if ui.add_enabled(idle, button).clicked() {
            let result = w.controller.aim(0.0, w.settings.s_max);
            report(state, result);
        }
    });
}

/// Arrows around a home button. Returns the direction asked, zero for home.
fn jog_pad(ui: &mut Ui, lang: Lang) -> Option<(f64, f64)> {
    let home = lang.t("Prise d'origine", "Home the machine");
    let pad = [
        [None, Some((Icon::Up, "Y+", (0.0, 1.0))), None],
        [
            Some((Icon::Left, "X-", (-1.0, 0.0))),
            Some((Icon::Home, home, (0.0, 0.0))),
            Some((Icon::Right, "X+", (1.0, 0.0))),
        ],
        [None, Some((Icon::Down, "Y-", (0.0, -1.0))), None],
    ];
    let mut go = None;
    egui::Grid::new("jog")
        .spacing(vec2(4.0, 4.0))
        .show(ui, |ui| {
            for line in pad {
                for cell in line {
                    let Some((icon, name, direction)) = cell else {
                        ui.label("");
                        continue;
                    };
                    if IconButton::new(icon, name).size(36.0).show(ui).clicked() {
                        go = Some(direction);
                    }
                }
                ui.end_row();
            }
        });
    go
}

pub fn console(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let height = (ui.available_height() - 42.0).max(40.0);
    egui::Frame::new()
        .fill(theme::FIELD)
        .corner_radius(3.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            let lines = w.controller.console();
            let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
            ScrollArea::both()
                .max_height(height)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show_rows(ui, row_height, lines.len(), |ui, range| {
                    for line in lines.range(range) {
                        let (mark, color) = match line.direction {
                            Direction::Sent => (">", theme::CYAN_BRIGHT),
                            Direction::Received => ("<", theme::TEXT),
                            Direction::Note => ("·", theme::MUTED),
                            Direction::Problem => ("!", theme::RED),
                        };
                        let text = RichText::new(format!("{mark} {}", line.text));
                        ui.add(egui::Label::new(text.monospace().color(color)).extend());
                    }
                });
        });
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 150.0).max(60.0);
        let field = ui.add(
            TextEdit::singleline(&mut state.dialogs.console_line)
                .hint_text("$$")
                .font(egui::TextStyle::Monospace)
                .desired_width(width),
        );
        call_it(&field, "Console");
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button(lang.t("Envoyer", "Send")).clicked() || enter {
            let line = std::mem::take(&mut state.dialogs.console_line);
            let result = w.controller.send_line(&line);
            report(state, result);
            field.request_focus();
        }
        if ui.button(lang.t("Vider", "Clear")).clicked() {
            w.controller.clear_console();
        }
    });
}

/// Summary of a job, shown before it starts and in the preview.
pub fn stats_grid(ui: &mut Ui, state: &State, stats: &cb_cam::JobStats) {
    let lang = state.lang();
    let unit = state.unit();
    let long = |mm: f64| match unit {
        Unit::Mm => format!("{:.2} m", mm / 1000.0),
        Unit::Inch => format!("{:.1} in", unit.show(mm)),
    };
    form("stats").show(ui, |ui| {
        row(ui, lang.t("Durée estimée", "Estimated time"), |ui| {
            ui.strong(duration_text(stats.estimated_duration_sec));
        });
        row(ui, lang.t("Laser allumé", "Laser on"), |ui| {
            ui.label(long(stats.cut_distance_mm))
        });
        row(ui, lang.t("Déplacements", "Travel"), |ui| {
            ui.label(long(stats.rapid_distance_mm))
        });
        row(ui, "Segments", |ui| {
            ui.label(stats.total_segments.to_string())
        });
        for layer in &stats.layers {
            row(ui, &layer.layer.to_string(), |ui| {
                let time = duration_text(layer.duration_sec);
                ui.label(format!("{time}, {}", long(layer.cut_distance_mm)))
            });
        }
    });
}
