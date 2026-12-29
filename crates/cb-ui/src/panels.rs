//! Panels on the right, which can be moved and stacked. This file holds the
//! ones about the drawing; `machine_panels` holds the ones about the machine.

use crate::actions::{Action, Dialog};
use crate::i18n::{dither_name, mode_name};
use crate::icons::{Icon, IconButton};
use crate::state::State;
use crate::widgets::{self, Number, call_it, combo, form, length, number, row, whole};
use crate::{laser_panels, machine_panels, quick, tune};
use cb_core::units::mm_per_min_to_mm_per_sec;
use cb_core::{Command, CutLayer, CutMode, DitherMode, ImageData, LayerId, ShapeId, ShapeKind};
use cb_mcp::Workspace;
use eframe::egui::{self, TextEdit, Ui, vec2};
use egui_dock::{DockState, NodeIndex, TabViewer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Layers,
    Variables,
    Pages,
    Laser,
    Head,
    Presets,
    Console,
}

/// The drawing above, the machine below.
pub fn default_layout() -> DockState<Panel> {
    let mut dock = DockState::new(vec![Panel::Layers, Panel::Variables, Panel::Pages]);
    dock.main_surface_mut().split_below(
        NodeIndex::root(),
        0.44,
        vec![Panel::Laser, Panel::Head, Panel::Presets, Panel::Console],
    );
    dock
}

pub struct Viewer<'a> {
    pub state: &'a mut State,
    pub w: &'a mut Workspace,
}

impl TabViewer for Viewer<'_> {
    type Tab = Panel;

    fn id(&mut self, tab: &mut Panel) -> egui::Id {
        egui::Id::unique(("panel", *tab))
    }

    fn title(&mut self, tab: &mut Panel) -> egui::WidgetText {
        let (fr, en) = match tab {
            Panel::Layers => ("Calques", "Layers"),
            Panel::Variables => ("Texte variable", "Variable text"),
            Panel::Pages => ("Pages", "Pages"),
            Panel::Laser => ("Laser", "Laser"),
            Panel::Head => ("Tête", "Head"),
            Panel::Presets => ("Préréglages", "Presets"),
            Panel::Console => ("Console", "Console"),
        };
        self.state.lang().t(fr, en).into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Panel) {
        let (state, w) = (&mut *self.state, &mut *self.w);
        match tab {
            Panel::Layers => layers(ui, state, w),
            Panel::Variables => variables(ui, state, w),
            Panel::Pages => pages(ui, state, w),
            Panel::Laser => laser_panels::job(ui, state, w),
            Panel::Head => laser_panels::head(ui, state, w),
            Panel::Presets => tune::presets_page(ui, state, w),
            Panel::Console => machine_panels::console(ui, state, w),
        }
    }

    fn is_closeable(&self, _tab: &Panel) -> bool {
        false
    }

    fn scroll_bars(&self, tab: &Panel) -> [bool; 2] {
        // The console scrolls by itself, to stay on the last line.
        [false, *tab != Panel::Console]
    }
}

fn layers(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let used: Vec<LayerId> = w
        .project
        .shapes()
        .iter()
        .flat_map(|s| s.leaves())
        .map(|l| l.shape.layer)
        .collect();
    let mut change: Option<CutLayer> = None;
    let mut chosen = None;
    let mut chips = Vec::new();
    let lang = state.lang();
    quick::material_menu(ui, state, w);
    egui::Grid::new("layers")
        .num_columns(6)
        .spacing(vec2(7.0, 4.0))
        .striped(true)
        .show(ui, |ui| {
            for title in [
                "",
                lang.t("Mode", "Mode"),
                "mm/min",
                "%",
                lang.t("Brûler", "Burn"),
                lang.t("Voir", "Show"),
            ] {
                ui.weak(title);
            }
            ui.end_row();
            let shown = |l: &&CutLayer| used.contains(&l.id) || l.id == state.layer;
            for layer in w.project.layers.iter().filter(shown) {
                let active = layer.id == state.layer;
                let chip = widgets::layer_chip(ui, layer, active, vec2(38.0, 20.0));
                if chip.clicked() {
                    chosen = Some(layer.id);
                }
                if !layer.is_guide_layer() {
                    chips.push((layer.id, chip));
                }
                if layer.is_guide_layer() {
                    ui.label(lang.t("Guide", "Guide"));
                    ui.label("–");
                    ui.label("–");
                    ui.label("–");
                } else {
                    ui.label(mode_name(layer.mode, lang));
                    ui.label(format!("{:.0}", layer.speed_mm_per_min));
                    ui.label(format!("{:.0}", layer.max_power_pct));
                    let mut on = layer.output_enabled;
                    let name = lang.t("Envoyer au laser", "Send to the laser");
                    if ui.checkbox(&mut on, "").on_hover_text(name).changed() {
                        change = Some(CutLayer {
                            output_enabled: on,
                            ..layer.clone()
                        });
                    }
                }
                let (icon, name) = if layer.visible {
                    (Icon::Eye, lang.t("Masquer", "Hide"))
                } else {
                    (Icon::EyeOff, lang.t("Afficher", "Show"))
                };
                if IconButton::new(icon, name).size(20.0).show(ui).clicked() {
                    change = Some(CutLayer {
                        visible: !layer.visible,
                        ..layer.clone()
                    });
                }
                ui.end_row();
            }
        });
    if let Some(layer) = chosen {
        state.layer = layer;
    }
    if let Some(layer) = change {
        state.run(w, Command::UpdateLayer { layer });
    }
    for (id, chip) in chips {
        quick::layer_menu(&chip, state, w, id);
    }
    ui.separator();
    if let Some(layer) = w.project.layer(state.layer).cloned() {
        layer_editor(ui, state, w, layer);
    }
    picture_editor(ui, state, w);
}

/// Text field that gives its value once, when the user leaves it.
fn text_on_exit(ui: &mut Ui, key: impl egui::AsIdSalt, value: &str, width: f32) -> Option<String> {
    let id = ui.make_persistent_id(key);
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| value.to_owned());
    let response = ui.add(TextEdit::singleline(&mut text).desired_width(width));
    call_it(&response, value);
    if response.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        return (text != value).then_some(text);
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    }
    None
}

fn layer_editor(ui: &mut Ui, state: &mut State, w: &mut Workspace, mut layer: CutLayer) {
    let before = layer.clone();
    let lang = state.lang();
    let unit = state.unit();
    let percent = || Number {
        range: 0.0..=100.0,
        speed: 0.5,
        decimals: 1,
        suffix: " %",
    };
    form("layer").show(ui, |ui| {
        row(ui, lang.t("Nom", "Name"), |ui| {
            let key = ("layer-name", layer.id);
            if let Some(name) = text_on_exit(ui, key, &layer.name, 130.0)
                && !name.trim().is_empty()
            {
                layer.name = name.trim().to_owned();
            }
            ui.color_edit_button_srgb(&mut layer.color);
        });
        if layer.is_guide_layer() {
            return;
        }
        row(ui, lang.t("Mode", "Mode"), |ui| {
            combo(
                ui,
                "mode",
                lang.t("Mode", "Mode"),
                130.0,
                mode_name(layer.mode, lang),
                |ui| {
                    for mode in CutMode::ALL {
                        ui.selectable_value(&mut layer.mode, mode, mode_name(mode, lang));
                    }
                },
            );
        });
        let name = lang.t("Vitesse", "Speed");
        row(ui, name, |ui| {
            let look = Number {
                range: 1.0..=w.settings.max_speed_mm_min,
                speed: 20.0,
                decimals: 0,
                suffix: " mm/min",
            };
            // Shown at the limit of a slower machine, but only changed by hand.
            let mut speed = layer.speed_mm_per_min.min(w.settings.max_speed_mm_min);
            if number(ui, &mut speed, look, name) {
                layer.speed_mm_per_min = speed;
            }
            ui.weak(format!("{:.1} mm/s", mm_per_min_to_mm_per_sec(speed)));
        });
        let name = lang.t("Puissance", "Power");
        row(ui, name, |ui| {
            if number(ui, &mut layer.max_power_pct, percent(), name) {
                layer.min_power_pct = layer.min_power_pct.min(layer.max_power_pct);
            }
        });
        if layer.mode == CutMode::Image {
            let name = lang.t("Puissance min.", "Min power");
            row(ui, name, |ui| {
                let look = Number {
                    range: 0.0..=layer.max_power_pct,
                    ..percent()
                };
                number(ui, &mut layer.min_power_pct, look, name);
            });
        }
        row(ui, "Passes", |ui| {
            whole(ui, &mut layer.passes, 1..=100, "Passes");
        });
        if layer.mode != CutMode::Line {
            let name = lang.t("Intervalle", "Interval");
            row(ui, name, |ui| {
                length(ui, unit, &mut layer.interval_mm, 0.01..=50.0, name);
                ui.weak(format!("{:.0} dpi", 25.4 / layer.interval_mm));
            });
        }
        let name = lang.t("Assistance d'air", "Air assist");
        row(ui, name, |ui| tune::switch(ui, &mut layer.air_assist, name));
    });
    if !layer.is_guide_layer() {
        let name = lang.t(
            "Tous les réglages de ce calque",
            "All the settings of this layer",
        );
        let size = vec2(ui.available_width(), 28.0);
        if widgets::large(ui, true, size, egui::Button::new(name)).clicked() {
            state.tune.page = tune::Page::Layer;
            state.ask(Action::Show(Dialog::Tune));
        }
    }
    if layer != before {
        state.run_live(w, Command::UpdateLayer { layer });
    }
}

/// Settings of the selected picture.
fn picture_editor(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let found: Option<(ShapeId, ImageData)> = match state.selection[..] {
        [id] => w.project.shape(id).and_then(|s| match &s.kind {
            ShapeKind::Image(image) => Some((id, image.clone())),
            _ => None,
        }),
        _ => None,
    };
    let Some((id, mut image)) = found else {
        return;
    };
    let lang = state.lang();
    let before = image.clone();
    ui.separator();
    ui.strong(lang.t("Image sélectionnée", "Selected picture"));
    let label = lang.t("Réglage automatique…", "Automatic settings…");
    if widgets::strong_button(ui, true, label).clicked() {
        state.ask(Action::Show(Dialog::Photo));
    }
    ui.horizontal(|ui| {
        if ui.button(lang.t("Détourer…", "Cut out…")).clicked() {
            state.ask(Action::Show(Dialog::Cutout));
        }
        let label = lang.t("Convertir en tracé…", "Convert to an outline…");
        if ui.button(label).clicked() {
            state.ask(Action::Show(Dialog::Trace));
        }
    });
    form("picture").show(ui, |ui| {
        row(ui, lang.t("Tramage", "Dithering"), |ui| {
            combo(
                ui,
                "dither",
                lang.t("Tramage", "Dithering"),
                150.0,
                dither_name(image.dither, lang),
                |ui| {
                    for mode in DitherMode::ALL {
                        ui.selectable_value(&mut image.dither, mode, dither_name(mode, lang));
                    }
                },
            );
        });
        if image.dither.has_lines() {
            let unit = state.unit();
            let name = lang.t("Écart des lignes", "Gap of the lines");
            row(ui, name, |ui| {
                widgets::length(ui, unit, &mut image.line_mm, 0.1..=20.0, name);
                ui.weak(unit.name());
            });
        }
        for (value, range, fr, en) in [
            (
                &mut image.brightness,
                -1.0..=1.0,
                "Luminosité",
                "Brightness",
            ),
            (&mut image.contrast, -1.0..=1.0, "Contraste", "Contrast"),
            (&mut image.gamma, 0.1..=5.0, "Gamma", "Gamma"),
            (&mut image.relief, 0.0..=1.0, "Ombres", "Shadows"),
            (&mut image.detail, 0.0..=1.0, "Détails", "Details"),
            (&mut image.sharpen, 0.0..=1.0, "Netteté", "Sharpness"),
        ] {
            row(ui, lang.t(fr, en), |ui| {
                ui.add(egui::Slider::new(value, range).max_decimals(2));
            });
        }
    });
    let label = lang.t("Étirer du noir au blanc", "Stretch from black to white");
    ui.checkbox(&mut image.stretch, label);
    ui.checkbox(&mut image.invert, lang.t("Négatif", "Negative"));
    if image != before {
        let kind = ShapeKind::Image(image);
        state.run_live(w, Command::SetShapeKind { id, kind });
    }
}

fn variables(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let mut data = w.project.variables.clone();
    let before = data.clone();
    let intro = lang.t(
        "Écrivez ces codes dans un texte. Ils sont remplacés à la gravure.",
        "Write these codes in a text. They are replaced when engraving.",
    );
    ui.add(egui::Label::new(intro).wrap());
    form("codes").show(ui, |ui| {
        for (code, value) in [
            ("{serial}", data.resolve("{serial}")),
            ("{date}", data.date.clone()),
            ("{time}", data.time.clone()),
            ("{csv:1}", data.resolve("{csv:1}").replace("{csv:1}", "–")),
        ] {
            row(ui, code, |ui| ui.weak(value));
        }
    });
    ui.separator();
    form("serial").show(ui, |ui| {
        row(ui, lang.t("Numéro", "Number"), |ui| {
            ui.add(egui::DragValue::new(&mut data.serial).update_while_editing(false));
        });
        row(ui, lang.t("Pas", "Step"), |ui| {
            ui.add(egui::DragValue::new(&mut data.serial_step).update_while_editing(false));
        });
        row(ui, lang.t("Chiffres", "Digits"), |ui| {
            ui.add(egui::DragValue::new(&mut data.serial_digits).range(0..=12));
        });
        if data.csv.len() > 1 {
            row(ui, lang.t("Ligne du tableau", "Table row"), |ui| {
                let last = data.csv.len() - 1;
                let mut line = data.csv_row + 1;
                ui.add(egui::DragValue::new(&mut line).range(1..=last));
                data.csv_row = line.max(1) - 1;
                ui.weak(format!("/ {last}"));
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.button(lang.t("Pièce suivante", "Next piece")).clicked() {
            data.advance();
        }
        let label = lang.t("Date et heure actuelles", "Current date and time");
        if ui.button(label).clicked() {
            (data.date, data.time) = crate::clock::date_and_time();
        }
        if ui
            .button(lang.t("Charger un CSV…", "Load a CSV…"))
            .clicked()
        {
            state.dialogs.wants_csv = true;
        }
        let label = lang.t("Retirer le tableau", "Remove the table");
        if !data.csv.is_empty() && ui.button(label).clicked() {
            data.csv.clear();
            data.csv_row = 0;
        }
    });
    if data != before {
        state.run_live(w, Command::SetVariables { variables: data });
    }
}

fn pages(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let mut command = None;
    let count = w.project.pages.len();
    egui::Grid::new("pages")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for (index, page) in w.project.pages.iter().enumerate() {
                let active = index == w.project.active_page;
                let label = format!(" {} ", index + 1);
                if ui.selectable_label(active, label).clicked() && !active {
                    command = Some(Command::SelectPage { index });
                }
                if let Some(name) = text_on_exit(ui, ("page", index), &page.name, 120.0) {
                    command = Some(Command::RenamePage { index, name });
                }
                let shapes = lang.t("formes", "shapes");
                ui.weak(format!("{} {shapes}", page.shapes.len()));
                if IconButton::new(Icon::Trash, lang.t("Supprimer la page", "Delete the page"))
                    .size(20.0)
                    .enabled(count > 1)
                    .show(ui)
                    .clicked()
                {
                    command = Some(Command::RemovePage { index });
                }
                ui.end_row();
            }
        });
    if ui
        .button(lang.t("Ajouter une page", "Add a page"))
        .clicked()
    {
        command = Some(Command::AddPage {
            name: (count + 1).to_string(),
        });
    }
    let note = lang.t(
        "Seule la page affichée est envoyée au laser.",
        "Only the page on screen goes to the laser.",
    );
    ui.add(egui::Label::new(egui::RichText::new(note).weak()).wrap());
    if let Some(command) = command {
        state.selection.clear();
        state.run(w, command);
    }
}
