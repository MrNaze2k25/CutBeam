//! Panels about the machine: laser, materials, moves and console.

use crate::i18n::Lang;
use crate::icons::{Icon, IconButton};
use crate::jobs::duration_text;
use crate::settings::Unit;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{self, call_it, combo, form, row};
use cb_cam::frame_gcode;
use cb_controller::{Confidence, Direction, MaterialSetting};
use cb_core::{Command, CutLayer};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{self, RichText, ScrollArea, TextEdit, Ui};

/// Shows the error of a request to the machine, if any.
pub fn report(state: &mut State, result: Result<(), cb_controller::ControllerError>) {
    if let Err(e) = result {
        state.problem(&e);
    }
}

pub fn note(ui: &mut Ui, text: &str) {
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

pub fn frame(state: &mut State, w: &mut Workspace) {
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
            if let Err(e) = w.start_job(&gcode) {
                state.refused(&e);
            }
        }
        Err(e) => state.problem(&e),
    }
}

pub fn material_text(m: &MaterialSetting, lang: Lang) -> String {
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
                "Choisissez votre machine dans l'onglet Laser pour voir ses réglages.",
                "Choose your machine in the Laser tab to see its settings.",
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
    note(
        ui,
        lang.t(
            "Ce sont des points de départ : faites un test de matériau. Ne passez jamais de PVC ni de vinyle au laser, ils dégagent du chlore.",
            "These are starting points: run a material test. Never laser PVC or vinyl, they give off chlorine.",
        ),
    );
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
