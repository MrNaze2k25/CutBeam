//! Engrave or cut, with the values of the chosen material, in one click on a
//! layer.

use crate::actions::{Action, Dialog};
use crate::i18n::Lang;
use crate::machine_panels::{material_text, note};
use crate::state::State;
use crate::theme;
use crate::tune::from_preset;
use crate::widgets::combo;
use cb_controller::{MaterialSetting, Operation};
use cb_core::{Command, CutLayer, CutMode, LayerId, ShapeKind};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{self, FontId, Popup, PopupCloseBehavior, Response, Ui, text::LayoutJob, vec2};

const WIDTH: f32 = 250.0;

/// The user's own settings, then the ones of the machine.
pub fn settings<'a>(
    state: &'a State,
    w: &'a Workspace,
) -> impl Iterator<Item = &'a MaterialSetting> {
    let shared = w.profile().map_or(&[][..], |p| &p.materials[..]);
    state.settings.materials.iter().chain(shared)
}

/// End of the names of the settings found with a photo of a test.
const OWN: &str = "mon test";
const PHOTO: &str = ", photo";

pub fn is_for_photos(m: &MaterialSetting) -> bool {
    m.name_fr.contains(PHOTO)
}

/// Names a setting that the user found, so that it can be told apart from the
/// ones of the machine.
pub fn own_setting(
    state: &State,
    w: &Workspace,
    material: String,
    setting: MaterialSetting,
    for_photos: bool,
) -> MaterialSetting {
    let named = |lang: Lang| {
        settings(state, w)
            .find(|m| m.material == material)
            .map_or_else(|| material.clone(), |m| material_name(m, lang))
    };
    let kind = if for_photos { PHOTO } else { "" };
    MaterialSetting {
        name_fr: format!("{}{kind}, {OWN}", named(Lang::Fr)),
        name_en: format!("{}{kind}, my test", named(Lang::En)),
        material: material.clone(),
        ..setting
    }
}

fn material_name(m: &MaterialSetting, lang: Lang) -> String {
    let known = match m.material.as_str() {
        "plywood" => lang.t("Contreplaqué", "Plywood"),
        "basswood" => lang.t("Tilleul", "Basswood"),
        "bamboo" => lang.t("Bambou", "Bamboo"),
        "mdf" => "MDF",
        "black_acrylic" => lang.t("Acrylique noir", "Black acrylic"),
        "leather" => lang.t("Cuir végétal", "Vegetable leather"),
        "cardboard" => lang.t("Carton", "Cardboard"),
        "slate" => lang.t("Ardoise", "Slate"),
        "stainless" => lang.t("Acier inox", "Stainless steel"),
        // "Maple 4 mm, cut" is about maple.
        _ => {
            let name = lang.t(&m.name_fr, &m.name_en);
            let name = name.split(',').next().unwrap_or(name);
            let end = name.find(|c: char| c.is_ascii_digit());
            return name[..end.unwrap_or(name.len())].trim().to_owned();
        }
    };
    known.to_owned()
}

/// Each material once, with its name.
fn materials(state: &State, w: &Workspace) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = Vec::new();
    for m in settings(state, w) {
        if !list.iter().any(|(key, _)| *key == m.material) {
            list.push((m.material.clone(), material_name(m, state.lang())));
        }
    }
    list
}

/// The chosen material, if this machine has values for it.
fn chosen(state: &State, list: &[(String, String)]) -> Option<(String, String)> {
    let key = state.settings.material.as_ref()?;
    list.iter().find(|(k, _)| k == key).cloned()
}

/// Menu of the materials, above the layers.
pub fn material_menu(ui: &mut Ui, state: &mut State, w: &Workspace) {
    let lang = state.lang();
    let list = materials(state, w);
    let now = chosen(state, &list);
    let name = lang.t("Matériau", "Material");
    ui.horizontal(|ui| {
        ui.label(name);
        if list.is_empty() {
            if ui
                .button(lang.t("Choisir ma machine…", "Choose my machine…"))
                .clicked()
            {
                state.ask(Action::Show(Dialog::MachineAssistant));
            }
            return;
        }
        let shown = now
            .as_ref()
            .map_or(lang.t("Choisir…", "Choose…"), |(_, name)| name);
        combo(ui, "material", name, 170.0, shown, |ui| {
            for (key, name) in &list {
                let active = now.as_ref().is_some_and(|(k, _)| k == key);
                if ui.selectable_label(active, name).clicked() {
                    state.settings.material = Some(key.clone());
                }
            }
        });
    });
    ui.add_space(2.0);
}

/// What a click on a layer offers.
pub fn layer_menu(chip: &Response, state: &mut State, w: &mut Workspace, id: LayerId) {
    Popup::from_toggle_button_response(chip)
        // The list may change with the chosen layer; the menu stays open.
        .id(egui::Id::unique(("layer-menu", id)))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(WIDTH);
            offer(ui, state, w, id);
        });
}

fn offer(ui: &mut Ui, state: &mut State, w: &mut Workspace, id: LayerId) {
    let lang = state.lang();
    let Some(layer) = w.project.layer(id).cloned() else {
        return;
    };
    let list = materials(state, w);
    if list.is_empty() {
        let text = lang.t(
            "Choisissez d'abord votre machine : CutBeam proposera ses réglages pour graver et couper.",
            "Choose your machine first: CutBeam then offers its values to engrave and cut.",
        );
        ui.add(egui::Label::new(text).wrap());
        if ui
            .button(lang.t("Choisir ma machine…", "Choose my machine…"))
            .clicked()
        {
            state.ask(Action::Show(Dialog::MachineAssistant));
            ui.close();
        }
        return;
    }
    let Some((key, name)) = chosen(state, &list) else {
        ui.strong(lang.t("Quel matériau ?", "Which material?"));
        for (key, name) in list {
            if ui.selectable_label(false, name).clicked() {
                state.settings.material = Some(key);
            }
        }
        return;
    };
    ui.strong(format!("{id} : {name}"));
    let pictures = only_pictures(w, id);
    let mut new = None;
    let options: Vec<MaterialSetting> = settings(state, w)
        .filter(|m| m.material == key)
        .cloned()
        .collect();
    for operation in [Operation::Engrave, Operation::Cut] {
        for m in options.iter().filter(|m| m.operation == operation) {
            let after = with_setting(&layer, m, pictures);
            let title = title(m, lang);
            if choice(ui, &title, &material_text(m, lang), after == layer) {
                new = Some(after);
            }
        }
    }
    let missing = |o: Operation| options.iter().all(|m| m.operation != o);
    if missing(Operation::Engrave) || missing(Operation::Cut) {
        let text = if missing(Operation::Engrave) {
            lang.t(
                "Pas de réglage connu pour graver ce matériau.",
                "No known values to engrave this material.",
            )
        } else {
            lang.t(
                "Pas de réglage connu pour couper ce matériau.",
                "No known values to cut this material.",
            )
        };
        note(ui, text);
    }
    if !state.settings.presets.is_empty() {
        ui.separator();
        ui.weak(lang.t("Mes préréglages", "My presets"));
        for preset in &state.settings.presets {
            let after = from_preset(&layer, preset);
            if ui.selectable_label(after == layer, &preset.name).clicked() {
                new = Some(after);
            }
        }
    }
    ui.separator();
    note(
        ui,
        lang.t(
            "Essayez d'abord sur une chute. La pièce ne se détache pas ? Ajoutez une passe. Trop clair ? Baissez la vitesse.",
            "Try on a scrap piece first. The part does not fall? Add a pass. Too pale? Lower the speed.",
        ),
    );
    if ui
        .button(lang.t("Test de matériau…", "Material test…"))
        .clicked()
    {
        state.ask(Action::Show(Dialog::MaterialTest));
        ui.close();
    }
    if let Some(layer) = new {
        state.run(w, Command::UpdateLayer { layer });
        ui.close();
    }
}

fn title(m: &MaterialSetting, lang: Lang) -> String {
    let word = match m.operation {
        Operation::Engrave if is_for_photos(m) => lang.t("Graver une photo", "Engrave a photo"),
        Operation::Engrave => lang.t("Graver", "Engrave"),
        Operation::Cut => lang.t("Couper", "Cut"),
    };
    let own = if m.name_fr.ends_with(OWN) {
        lang.t(" (mon test)", " (my test)")
    } else {
        ""
    };
    match m.thickness_mm {
        Some(mm) => format!("{word} {mm} mm{own}"),
        None => format!("{word}{own}"),
    }
}

/// Large button with its values under its name.
fn choice(ui: &mut Ui, title: &str, values: &str, active: bool) -> bool {
    let mut text = LayoutJob::default();
    let line = |size, color| egui::TextFormat::simple(FontId::proportional(size), color);
    let (strong, weak) = if active {
        (egui::Color32::WHITE, egui::Color32::WHITE)
    } else {
        (theme::TEXT, theme::MUTED)
    };
    text.append(&format!("{title}\n"), 0.0, line(14.0, strong));
    text.append(values, 0.0, line(11.5, weak));
    let mut button = egui::Button::new(text).min_size(vec2(WIDTH, 42.0));
    if active {
        button = button.fill(theme::CYAN);
    }
    ui.add(button).clicked()
}

fn only_pictures(w: &Workspace, id: LayerId) -> bool {
    let mut any = false;
    for leaf in w.project.shapes().iter().flat_map(|s| s.leaves()) {
        if leaf.shape.layer == id {
            any = true;
            if !matches!(leaf.shape.kind, ShapeKind::Image(_)) {
                return false;
            }
        }
    }
    any
}

/// The layer with the values of a material. A layer of pictures stays one.
fn with_setting(layer: &CutLayer, m: &MaterialSetting, pictures: bool) -> CutLayer {
    let mut new = layer_for_material(layer, m);
    if m.operation == Operation::Engrave {
        if pictures {
            new.mode = CutMode::Image;
        } else if layer.mode == CutMode::OffsetFill {
            new.mode = layer.mode;
        }
    }
    new
}
