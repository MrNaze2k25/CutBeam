//! Looks at a photo and offers settings that keep its light and its shadows.
//! The result is shown burnt, on the chosen material.

use crate::actions::{Action, Dialog};
use crate::i18n::{Explain, Lang, dither_name};
use crate::jobs::Background;
use crate::machine_panels::{material_text, note};
use crate::quick;
use crate::settings::Unit;
use crate::state::State;
use crate::surface::{Surface, burn};
use crate::theme;
use crate::widgets::{Number, call_it, form, length, number, row, strong_button};
use cb_cam::picture_dots;
use cb_controller::{MaterialSetting, Operation};
use cb_core::photo::{PhotoStyle, Remark, propose};
use cb_core::{Command, CutLayer, CutMode, DitherMode, ImageData, LayerId, ShapeId, ShapeKind};
use cb_mcp::{Workspace, workspace::layer_for_material};
use eframe::egui::{
    self, Color32, ColorImage, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, vec2,
};

const STYLES: [(PhotoStyle, &str, &str); 3] = [
    (PhotoStyle::Soft, "Doux", "Soft"),
    (PhotoStyle::Natural, "Naturel", "Natural"),
    (PhotoStyle::Strong, "Contrasté", "Strong"),
];
/// Dots drawn in a view. More would not be seen.
const MOST_DOTS: f64 = 1.2e6;
/// Side of the copy used for the views.
const VIEW_PX: u32 = 1100;

/// What the proposals depend on.
#[derive(Clone, PartialEq)]
struct Key {
    id: ShapeId,
    lightens: bool,
    interval_mm: f64,
    size: (f64, f64),
    material: Option<String>,
    mask: Option<usize>,
}

struct Offer {
    image: ImageData,
    view: ColorImage,
}

struct Found {
    key: Key,
    remarks: Vec<Remark>,
    before: ColorImage,
    offers: Vec<Offer>,
}

pub struct PhotoForm {
    find: Background<Found>,
    key: Option<Key>,
    remarks: Vec<Remark>,
    before: Option<TextureHandle>,
    offers: Vec<(ImageData, TextureHandle)>,
    chosen: usize,
    /// The chosen proposal, with the changes of the user.
    draft: Option<ImageData>,
    show_before: bool,
    render: Background<(ImageData, ColorImage)>,
    shown: Option<(ImageData, TextureHandle)>,
    set_laser: bool,
}

impl Default for PhotoForm {
    fn default() -> Self {
        Self {
            find: Background::default(),
            key: None,
            remarks: Vec::new(),
            before: None,
            offers: Vec::new(),
            chosen: 1,
            draft: None,
            show_before: false,
            render: Background::default(),
            shown: None,
            set_laser: true,
        }
    }
}

impl PhotoForm {
    pub fn is_ready(&self) -> bool {
        self.draft.is_some() && !self.find.is_busy() && !self.render.is_busy()
    }
}

fn view(image: &ImageData, interval_mm: f64, surface: Surface, side: usize) -> ColorImage {
    let dots = picture_dots(&image.reduced(VIEW_PX), interval_mm, MOST_DOTS);
    burn(&dots, surface, 0.95, side)
}

fn look(key: Key, image: &ImageData) -> Found {
    let surface = Surface::of(key.material.as_deref());
    let interval = key.interval_mm;
    let mut remarks = Vec::new();
    let offers = STYLES
        .iter()
        .map(|(style, ..)| {
            let found = propose(image, *style, key.lightens, interval);
            remarks = found.remarks;
            Offer {
                view: view(&found.image, interval, surface, 300),
                image: found.image,
            }
        })
        .collect();
    Found {
        before: view(image, interval, surface, 700),
        key,
        remarks,
        offers,
    }
}

/// Engraving values known for the material, the user's own ones first. Those
/// found with a photo of a test are made for pictures.
fn preset(state: &State, w: &Workspace) -> Option<MaterialSetting> {
    let list: Vec<&MaterialSetting> = quick::settings(state, w)
        .filter(|m| Some(&m.material) == state.settings.material.as_ref())
        .filter(|m| m.operation == Operation::Engrave)
        .collect();
    let best = list.iter().find(|m| quick::is_for_photos(m));
    best.or(list.first()).map(|m| (*m).clone())
}

/// Speed and power for a photo. A dithered picture needs a little less heat
/// than a filled shape, because its dots spread over their neighbours.
fn laser(layer: &CutLayer, m: &MaterialSetting, w: &Workspace) -> CutLayer {
    let max = w.settings.max_speed_mm_min;
    let ease = if quick::is_for_photos(m) { 1.0 } else { 0.8 };
    let mut new = layer_for_material(layer, m);
    new.mode = CutMode::Image;
    let wanted = m.speed_mm_min / ease;
    new.speed_mm_per_min = wanted.min(max).round();
    if wanted > max {
        new.max_power_pct = (m.power_pct * ease * max / m.speed_mm_min).clamp(1.0, 100.0);
    }
    new.min_power_pct = 0.0;
    new.bidirectional = true;
    // Room to reach the full speed outside of the picture.
    let speed = new.speed_mm_per_min / 60.0;
    let run_up = speed * speed / (2.0 * w.settings.acceleration_mm_s2.max(1.0)) + 1.0;
    new.overscan_mm = run_up.clamp(1.0, 30.0).ceil();
    new
}

/// Layer to engrave the picture on: its own one when nothing else is there.
fn layer_for(w: &Workspace, id: ShapeId, own: LayerId) -> LayerId {
    let used = |layer: LayerId, skip: Option<ShapeId>| {
        w.project
            .shapes()
            .iter()
            .filter(|s| Some(s.id) != skip)
            .flat_map(|s| s.leaves())
            .any(|l| l.shape.layer == layer && !matches!(l.shape.kind, ShapeKind::Image(_)))
    };
    let empty = |layer: LayerId| {
        w.project
            .shapes()
            .iter()
            .flat_map(|s| s.leaves())
            .all(|l| l.shape.layer != layer)
    };
    if !own.is_guide_layer() && !used(own, Some(id)) {
        return own;
    }
    LayerId::all()
        .find(|l| !l.is_guide_layer() && empty(*l))
        .unwrap_or(own)
}

impl Explain for Remark {
    fn explain(&self, lang: Lang) -> String {
        let (fr, en) = match self {
            Self::Drawing => (
                "C'est un dessin, pas une photo : noir et blanc nets, sans tramage.",
                "This is a drawing, not a photo: plain black and white, no dithering.",
            ),
            Self::Dark => (
                "Photo sombre : je l'éclaircis.",
                "Dark photo: made lighter.",
            ),
            Self::Bright => (
                "Photo très claire : je la renforce.",
                "Pale photo: made stronger.",
            ),
            Self::Flat => (
                "Peu de contraste : j'étire du noir au blanc.",
                "Little contrast: stretched from black to white.",
            ),
            Self::UnevenLight => (
                "Ombres et lumières fortes : je rééquilibre pour garder les détails.",
                "Strong light and shade: evened out to keep the details.",
            ),
            Self::Soft => (
                "Détails discrets : je les fais ressortir.",
                "Faint details: brought out.",
            ),
            Self::FewPixels => (
                "Image trop petite pour cette taille : elle sera floue. Réduisez-la ou prenez une photo plus grande.",
                "Too few pixels for this size: it will look blurred. Make it smaller or take a larger photo.",
            ),
        };
        lang.t(fr, en).to_owned()
    }
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(660.0);
    let Some((id, image)) = crate::making::selected_picture(state, w) else {
        return note(ui, lang.t("Sélectionnez une photo.", "Select a photo."));
    };
    // The picture may have been resized on the bed: what counts is its real
    // size on the material.
    let scale = w.project.shape(id).map_or(1.0, |s| {
        let size = s.affine().determinant().abs().sqrt();
        if size.is_finite() && size > 0.0 {
            size
        } else {
            1.0
        }
    });
    let own_size = (image.width_mm, image.height_mm);
    let image = ImageData {
        width_mm: image.width_mm * scale,
        height_mm: image.height_mm * scale,
        ..image.clone()
    };
    let mut cut_out = false;
    ui.horizontal(|ui| {
        quick::material_menu(ui, state, w);
        let label = if image.mask.is_some() {
            lang.t("Corriger le détourage…", "Correct the cut-out…")
        } else {
            lang.t("Détourer le fond…", "Remove the background…")
        };
        cut_out = ui.button(label).clicked();
    });
    if cut_out {
        state.ask(Action::Show(Dialog::Cutout));
    }
    let material = state.settings.material.clone();
    let preset = preset(state, w);
    let interval = preset.as_ref().map_or(0.1, |m| m.interval_mm);
    let key = Key {
        id,
        lightens: Surface::lightens(material.as_deref()),
        interval_mm: interval,
        size: (image.width_mm, image.height_mm),
        material,
        mask: image.mask_id(),
    };
    let ctx = ui.ctx().clone();
    let f = &mut state.dialogs.photo;
    let texture =
        |name: &str, view: ColorImage| ctx.load_texture(name, view, egui::TextureOptions::LINEAR);
    if let Some(found) = f.find.poll() {
        f.key = Some(found.key);
        f.remarks = found.remarks;
        f.before = Some(texture("photo-before", found.before));
        f.offers = found
            .offers
            .into_iter()
            .map(|o| (o.image, texture("photo-offer", o.view)))
            .collect();
        // A picture drawn with lines stays so.
        let lines = f.draft.take().filter(|d| d.dither.has_lines());
        let lines = lines.or_else(|| image.dither.has_lines().then(|| image.clone()));
        f.draft = f.offers.get(f.chosen).map(|(i, _)| i.clone());
        if let (Some(draft), Some(lines)) = (&mut f.draft, &lines) {
            copy_lines(draft, lines);
        }
        f.shown = None;
    }
    let current = f.key.as_ref() == Some(&key);
    if !current && !f.find.is_busy() {
        let (key, image) = (key.clone(), image.clone());
        f.find.start(ui.ctx(), move || look(key, &image));
    }
    if let Some((image, view)) = f.render.poll() {
        f.shown = Some((image, texture("photo-view", view)));
    }
    if !current || f.draft.is_none() {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.spinner();
            ui.label(lang.t("Je regarde la photo…", "Looking at the photo…"));
        });
        ui.add_space(40.0);
        return;
    }
    let surface = Surface::of(key.material.as_deref());
    ui.horizontal_top(|ui| {
        big_view(ui, f, lang, interval, surface);
        ui.vertical(|ui| {
            ui.set_width(200.0);
            offers(ui, f, lang);
        });
    });
    for remark in &f.remarks {
        let color = if *remark == Remark::FewPixels {
            theme::AMBER
        } else {
            theme::TEXT
        };
        let text = RichText::new(remark.explain(lang)).color(color);
        ui.add(egui::Label::new(text).wrap());
    }
    drawn_with(ui, f, lang, unit);
    sliders(ui, f, lang);
    let own = w.project.shape(id).map_or(LayerId::DEFAULT, |s| s.layer);
    let target = layer_for(w, id, own);
    let laser = preset.as_ref().and_then(|m| {
        let layer = w.project.layer(target)?;
        Some(laser(layer, m, w))
    });
    let f = &mut state.dialogs.photo;
    ui.separator();
    match &laser {
        Some(layer) => {
            let name = lang.t("Régler aussi le laser :", "Set the laser too:");
            let values = MaterialSetting {
                speed_mm_min: layer.speed_mm_per_min,
                power_pct: layer.max_power_pct,
                passes: layer.passes,
                ..preset.clone().unwrap_or_else(|| blank_setting(layer))
            };
            let text = format!("{name} {target}, {}", material_text(&values, lang));
            ui.checkbox(&mut f.set_laser, text);
        }
        None => note(
            ui,
            lang.t(
                "Choisissez la machine et le matériau pour régler aussi la vitesse et la puissance.",
                "Choose the machine and the material to set the speed and the power too.",
            ),
        ),
    }
    note(
        ui,
        lang.t(
            "Le rendu est une simulation. Essayez sur une chute : le bois décide.",
            "The view is a simulation. Try on a scrap piece: the wood decides.",
        ),
    );
    if !strong_button(ui, true, lang.t("Appliquer", "Apply")).clicked() {
        return;
    }
    let Some(mut draft) = f.draft.clone() else {
        return;
    };
    (draft.width_mm, draft.height_mm) = own_size;
    let mut commands = vec![Command::SetShapeKind {
        id,
        kind: ShapeKind::Image(draft),
    }];
    if target != own {
        commands.push(Command::SetShapeLayer {
            ids: vec![id],
            layer: target,
        });
    }
    let known = w.project.layer(target).cloned();
    let layer = match laser.filter(|_| f.set_laser) {
        Some(layer) => Some(layer),
        // Any other mode would leave the photo out or fill its frame.
        None => known.map(|l| CutLayer {
            mode: CutMode::Image,
            ..l
        }),
    };
    commands.extend(layer.map(|layer| Command::UpdateLayer { layer }));
    if state.run(w, Command::Batch { commands }).is_some() {
        state.layer = target;
        state.dialogs.photo = PhotoForm::default();
        state.dialogs.close(Dialog::Photo);
    }
}

fn blank_setting(layer: &CutLayer) -> MaterialSetting {
    MaterialSetting {
        material: String::new(),
        name_fr: String::new(),
        name_en: String::new(),
        operation: Operation::Engrave,
        thickness_mm: None,
        speed_mm_min: layer.speed_mm_per_min,
        power_pct: layer.max_power_pct,
        passes: layer.passes,
        interval_mm: layer.interval_mm,
        air_assist: layer.air_assist,
    }
}

fn fit(size: egui::Vec2, room: egui::Vec2) -> egui::Vec2 {
    size * (room.x / size.x.max(1.0)).min(room.y / size.y.max(1.0))
}

/// Lower on a small screen, so that the buttons stay in sight.
fn view_height(ui: &Ui) -> f32 {
    (ui.ctx().content_rect().height() - 400.0).clamp(150.0, 300.0)
}

/// The photo as it will be burnt, or as it was.
fn big_view(ui: &mut Ui, f: &mut PhotoForm, lang: Lang, interval_mm: f64, surface: Surface) {
    let room = vec2(440.0, view_height(ui));
    ui.vertical(|ui| {
        ui.set_width(room.x);
        let (area, _) = ui.allocate_exact_size(room, Sense::hover());
        ui.painter().rect_filled(area, 3.0, theme::FIELD);
        let fresh = match (&f.shown, &f.draft) {
            (Some((shown, _)), Some(draft)) => shown == draft,
            _ => false,
        };
        if !fresh
            && !f.render.is_busy()
            && !ui.input(|i| i.pointer.any_down())
            && let Some(draft) = f.draft.clone()
        {
            f.render.start(ui.ctx(), move || {
                let view = view(&draft, interval_mm, surface, 700);
                (draft, view)
            });
        }
        let texture = if f.show_before {
            f.before.as_ref()
        } else {
            let offer = f.offers.get(f.chosen).map(|(_, t)| t);
            f.shown.as_ref().map(|(_, t)| t).or(offer)
        };
        if let Some(texture) = texture {
            let size = fit(texture.resolution_vec2(), room - vec2(8.0, 8.0));
            let place = egui::Rect::from_center_size(area.center(), size);
            let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter()
                .image(texture.id(), place, whole, Color32::WHITE);
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut f.show_before, true, lang.t("Avant", "Before"));
            ui.selectable_value(&mut f.show_before, false, lang.t("Après", "After"));
            if !fresh {
                ui.spinner();
            }
        });
    });
}

/// The three proposals, one click each.
fn offers(ui: &mut Ui, f: &mut PhotoForm, lang: Lang) {
    let mut picked = None;
    let height = view_height(ui) / 3.0 - 2.0;
    for (index, ((_, texture), (_, fr, en))) in f.offers.iter().zip(STYLES).enumerate() {
        let name = lang.t(fr, en);
        let (area, response) = ui.allocate_exact_size(vec2(196.0, height), Sense::click());
        let active = index == f.chosen;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, name));
        let painter = ui.painter();
        painter.rect_filled(area, 3.0, theme::FIELD);
        let size = fit(texture.resolution_vec2(), vec2(126.0, height - 6.0));
        let place = egui::Rect::from_center_size(area.left_center() + vec2(66.0, 0.0), size);
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(texture.id(), place, whole, Color32::WHITE);
        painter.text(
            area.right_center() - vec2(6.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            name,
            egui::FontId::proportional(12.0),
            theme::TEXT,
        );
        let edge = if active {
            Stroke::new(2.0, theme::CYAN_BRIGHT)
        } else if response.hovered() || response.has_focus() {
            Stroke::new(1.0, theme::TEXT)
        } else {
            Stroke::new(1.0, theme::BORDER)
        };
        painter.rect_stroke(area, 3.0, edge, StrokeKind::Inside);
        if response.clicked() {
            picked = Some(index);
        }
    }
    if let Some(index) = picked {
        f.chosen = index;
        f.show_before = false;
        let lines = f.draft.take().filter(|d| d.dither.has_lines());
        f.draft = f.offers.get(index).map(|(i, _)| i.clone());
        if let (Some(draft), Some(lines)) = (&mut f.draft, &lines) {
            copy_lines(draft, lines);
        }
    }
}

fn copy_lines(to: &mut ImageData, from: &ImageData) {
    to.dither = from.dither;
    to.line_mm = from.line_mm;
    to.line_angle_deg = from.line_angle_deg;
}

/// Dots, or lines of several kinds.
fn drawn_with(ui: &mut Ui, f: &mut PhotoForm, lang: Lang, unit: Unit) {
    // Going back to the dots gives the ones of the proposal.
    let dots = f.offers.get(f.chosen).map(|(i, _)| i.dither);
    let Some(draft) = &mut f.draft else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(lang.t("Dessin", "Drawn with"));
        let lines = draft.dither.has_lines();
        if ui
            .selectable_label(!lines, lang.t("Points", "Dots"))
            .clicked()
            && let Some(dots) = dots
        {
            draft.dither = dots;
        }
        for mode in DitherMode::ALL.into_iter().filter(|m| m.has_lines()) {
            ui.selectable_value(&mut draft.dither, mode, dither_name(mode, lang));
        }
        if !draft.dither.has_lines() {
            return;
        }
        ui.separator();
        let name = lang.t("Écart", "Gap");
        ui.label(name);
        length(ui, unit, &mut draft.line_mm, 0.1..=20.0, name);
        ui.weak(unit.name());
        if draft.dither != DitherMode::Spiral {
            let name = lang.t("Angle", "Angle");
            ui.label(name);
            let look = Number {
                range: -90.0..=90.0,
                speed: 1.0,
                decimals: 0,
                suffix: "°",
            };
            number(ui, &mut draft.line_angle_deg, look, name);
        }
    });
}

fn sliders(ui: &mut Ui, f: &mut PhotoForm, lang: Lang) {
    let Some(draft) = &mut f.draft else {
        return;
    };
    let before = draft.clone();
    ui.horizontal_top(|ui| {
        let mut column = |id: &str, list: [(&mut f64, f64, &str, &str); 3]| {
            form(id).show(ui, |ui| {
                for (value, low, fr, en) in list {
                    let name = lang.t(fr, en);
                    row(ui, name, |ui| {
                        ui.spacing_mut().slider_width = 130.0;
                        let slider = egui::Slider::new(value, low..=1.0).max_decimals(2);
                        call_it(&ui.add(slider), name);
                    });
                }
            });
        };
        column(
            "photo-light",
            [
                (&mut draft.brightness, -1.0, "Luminosité", "Brightness"),
                (&mut draft.contrast, -1.0, "Contraste", "Contrast"),
                (
                    &mut draft.relief,
                    0.0,
                    "Équilibre des ombres",
                    "Balance the shadows",
                ),
            ],
        );
        let mut middle = draft.gamma.ln();
        column(
            "photo-detail",
            [
                (&mut middle, -1.0, "Tons moyens", "Middle tones"),
                (&mut draft.detail, 0.0, "Détails", "Details"),
                (&mut draft.sharpen, 0.0, "Netteté", "Sharpness"),
            ],
        );
        if (middle - draft.gamma.ln()).abs() > 1e-9 {
            draft.gamma = middle.exp();
        }
    });
    if *draft != before {
        f.show_before = false;
    }
}
