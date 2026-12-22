//! Windows that make or arrange parts: picture outlines, boxes, nesting, and
//! the rotary attachment.

use crate::actions::Dialog;
use crate::dialogs::finish;
use crate::i18n::{Explain, Lang};
use crate::jobs::Background;
use crate::state::{State, Tone};
use crate::theme;
use crate::widgets::{
    Number, call_it, combo, form, layer_combo, length, number, row, strong_button,
};
use cb_cam::RotaryKind;
use cb_controller::ControllerState;
use cb_core::boxes::{BoxError, BoxOptions, Side, lay_out, panels};
use cb_core::geom::flatten;
use cb_core::kurbo::{Affine, BezPath, Rect, Shape as _};
use cb_core::nest::{NestOptions, Nesting, nest};
use cb_core::trace::{TraceError, TraceOptions, best_threshold, trace};
use cb_core::{Command, CommandError, ImageData, LayerId, NewShape, ShapeId, ShapeKind};
use cb_mcp::Workspace;
use eframe::egui::{
    self, Color32, ColorImage, Painter, Pos2, RichText, Sense, Stroke, TextureHandle, Ui, pos2,
    vec2,
};

/// Points drawn in a small view. More would only slow the window down.
const MAX_DRAWN: usize = 80_000;

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

fn warn(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::AMBER)).wrap());
}

/// White page that shows `bounds`, Y up, with the way to the screen.
fn page(
    ui: &mut Ui,
    height: f32,
    bounds: Rect,
) -> (Painter, egui::Rect, impl Fn(f64, f64) -> Pos2 + use<>) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 3.0, theme::FIELD);
    let inner = area.shrink(8.0);
    let scale = (f64::from(inner.width()) / bounds.width().max(1e-6))
        .min(f64::from(inner.height()) / bounds.height().max(1e-6));
    let (middle, center) = (inner.center(), bounds.center());
    let place = move |x: f64, y: f64| {
        middle
            + vec2(
                ((x - center.x) * scale) as f32,
                ((center.y - y) * scale) as f32,
            )
    };
    let sheet = egui::Rect::from_two_pos(place(bounds.x0, bounds.y0), place(bounds.x1, bounds.y1));
    painter.rect_filled(sheet, 0.0, Color32::WHITE);
    (painter, sheet, place)
}

/// What an outline depends on.
#[derive(Clone, PartialEq)]
struct TraceKey {
    id: ShapeId,
    options: TraceOptions,
    look: (f64, f64, f64, bool),
}

struct Traced {
    key: TraceKey,
    path: Result<BezPath, TraceError>,
    lines: Vec<Vec<[f64; 2]>>,
    preview: ColorImage,
}

pub struct TraceForm {
    options: TraceOptions,
    /// Picture whose threshold was already chosen.
    tuned: Option<ShapeId>,
    layer: LayerId,
    delete: bool,
    task: Background<Traced>,
    result: Option<(Traced, TextureHandle)>,
}

impl Default for TraceForm {
    fn default() -> Self {
        Self {
            options: TraceOptions::default(),
            tuned: None,
            layer: LayerId::DEFAULT,
            delete: false,
            task: Background::default(),
            result: None,
        }
    }
}

impl TraceForm {
    pub fn is_ready(&self) -> bool {
        self.result.is_some() && !self.task.is_busy()
    }
}

/// The selection, when it is a single picture.
pub fn selected_picture<'a>(state: &State, w: &'a Workspace) -> Option<(ShapeId, &'a ImageData)> {
    let [id] = state.selection[..] else {
        return None;
    };
    match &w.project.shape(id)?.kind {
        ShapeKind::Image(image) => Some((id, image)),
        _ => None,
    }
}

fn follow_picture(key: TraceKey, image: &ImageData) -> Traced {
    let path = trace(image, &key.options);
    let tolerance = image.width_mm.max(image.height_mm) / 1500.0;
    let lines = path.as_ref().map_or_else(
        |_| Vec::new(),
        |path| {
            flatten(path, tolerance)
                .into_iter()
                .map(|l| l.points.iter().map(|p| [p.x, p.y]).collect())
                .collect()
        },
    );
    // Small and pale, so that the outline stands out.
    let step = image.width_px.max(image.height_px).div_ceil(400).max(1);
    let (w, h) = (
        image.width_px.div_ceil(step),
        image.height_px.div_ceil(step),
    );
    let gray = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x * step, y * step)))
        .map(|(x, y)| {
            let index = y as usize * image.width_px as usize + x as usize;
            let v = image.pixels.get(index).map_or(255, |p| image.adjust(*p));
            Color32::from_gray(150 + (u32::from(v) * 105 / 255) as u8)
        })
        .collect();
    Traced {
        key,
        path,
        lines,
        preview: ColorImage::new([w as usize, h as usize], gray),
    }
}

pub fn trace_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    ui.set_width(420.0);
    let Some((id, image)) = selected_picture(state, w) else {
        return note(ui, lang.t("Sélectionnez une image.", "Select a picture."));
    };
    let transform = w.project.shape(id).map(|s| s.transform);
    let f = &mut state.dialogs.trace;
    if f.tuned != Some(id) {
        f.tuned = Some(id);
        f.options.threshold = best_threshold(image);
    }
    let key = TraceKey {
        id,
        options: f.options,
        look: (image.brightness, image.contrast, image.gamma, image.invert),
    };
    if let Some(traced) = f.task.poll() {
        let options = egui::TextureOptions::LINEAR;
        let texture = ui
            .ctx()
            .load_texture("trace", traced.preview.clone(), options);
        f.result = Some((traced, texture));
    }
    let current = f.result.as_ref().is_some_and(|(r, _)| r.key == key);
    if !current && !f.task.is_busy() {
        let (key, image) = (key.clone(), image.clone());
        f.task.start(ui.ctx(), move || follow_picture(key, &image));
    }
    let (x, y) = (image.width_mm / 2.0, image.height_mm / 2.0);
    let (painter, sheet, place) = page(ui, 250.0, Rect::new(-x, -y, x, y));
    let mut points = 0;
    if let Some((result, texture)) = f.result.as_ref().filter(|(r, _)| r.key.id == id) {
        let whole = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), sheet, whole, Color32::WHITE);
        let stroke = Stroke::new(1.3, theme::CYAN);
        for line in &result.lines {
            points += line.len();
            if points > MAX_DRAWN {
                break;
            }
            let line = line.iter().map(|p| place(p[0], p[1])).collect();
            painter.add(egui::Shape::closed_line(line, stroke));
        }
    }
    form("trace").show(ui, |ui| {
        let name = lang.t("Seuil", "Threshold");
        row(ui, name, |ui| {
            let slider = egui::Slider::new(&mut f.options.threshold, 0..=254);
            call_it(&ui.add(slider), name);
            if ui.button(lang.t("Automatique", "Automatic")).clicked() {
                f.tuned = None;
            }
        });
        let name = lang.t("Lissage", "Smoothing");
        row(ui, name, |ui| {
            let mut percent = f.options.smoothing * 100.0;
            let slider = egui::Slider::new(&mut percent, 0.0..=100.0)
                .max_decimals(0)
                .suffix(" %");
            let response = ui.add(slider);
            call_it(&response, name);
            if response.changed() {
                f.options.smoothing = percent / 100.0;
            }
        });
        let name = lang.t("Ignorer les taches", "Ignore spots");
        row(ui, name, |ui| {
            let look = Number {
                range: 0.0..=100_000.0,
                speed: 1.0,
                decimals: 0,
                suffix: " px",
            };
            number(ui, &mut f.options.speckle_px, look, name);
        });
        row(ui, lang.t("Calque", "Layer"), |ui| {
            layer_combo(ui, "trace-layer", &mut f.layer)
        });
    });
    let label = lang.t("Supprimer l'image", "Delete the picture");
    ui.checkbox(&mut f.delete, label);
    if points > MAX_DRAWN {
        let text = lang.t(
            "Beaucoup de détails : une photo se grave mieux en mode Image.",
            "Many details: a photo is better engraved in Picture mode.",
        );
        warn(ui, text);
    }
    let mut ready = None;
    if let Some((result, _)) = f.result.as_ref().filter(|(r, _)| r.key == key) {
        match &result.path {
            Ok(path) => ready = Some(path.clone()),
            Err(e) => warn(ui, &e.explain(lang)),
        }
    }
    let (layer, delete) = (f.layer, f.delete);
    ui.horizontal(|ui| {
        let label = lang.t("Créer le tracé", "Create the outline");
        let clicked = strong_button(ui, ready.is_some(), label).clicked();
        if !current {
            ui.spinner();
        }
        if let (true, Some(path), Some(transform)) = (clicked, ready, transform) {
            let mut outline = NewShape::path(layer, path);
            outline.transform = transform;
            let command = Command::traced(id, outline, delete);
            finish(state, w, Dialog::Trace, command);
        }
    });
}

impl Explain for TraceError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (Lang::En, e) => e.to_string(),
            (Lang::Fr, Self::Nothing) => "Aucun contour trouvé : changez le seuil.".into(),
            (Lang::Fr, Self::TooComplex) => {
                "Trop de détails pour un tracé. Changez le seuil ou simplifiez l'image.".into()
            }
        }
    }
}

impl Explain for BoxError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (Lang::En, e) => e.to_string(),
            (Lang::Fr, Self::BadValue(name)) => format!("Valeur invalide : {name}."),
            (Lang::Fr, Self::TooSmall) => {
                "La boîte est trop petite pour cette épaisseur de plaque.".into()
            }
        }
    }
}

fn side_name(side: Side, lang: Lang) -> &'static str {
    match side {
        Side::Front => lang.t("Avant", "Front"),
        Side::Back => lang.t("Arrière", "Back"),
        Side::Left => lang.t("Gauche", "Left"),
        Side::Right => lang.t("Droite", "Right"),
        Side::Bottom => lang.t("Fond", "Bottom"),
        Side::Top => lang.t("Couvercle", "Lid"),
    }
}

pub fn box_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let layer = state.layer;
    ui.set_width(420.0);
    let o: &mut BoxOptions = &mut state.dialogs.box_options;
    form("box").show(ui, |ui| {
        row(ui, lang.t("Mesures", "Sizes"), |ui| {
            ui.selectable_value(&mut o.inside, false, lang.t("Extérieures", "Outside"));
            ui.selectable_value(&mut o.inside, true, lang.t("Intérieures", "Inside"));
        });
        for (value, range, fr, en) in [
            (&mut o.width_mm, 1.0..=5000.0, "Largeur", "Width"),
            (&mut o.depth_mm, 1.0..=5000.0, "Profondeur", "Depth"),
            (&mut o.height_mm, 1.0..=5000.0, "Hauteur", "Height"),
            (&mut o.thickness_mm, 0.1..=100.0, "Épaisseur", "Thickness"),
            (&mut o.finger_mm, 1.0..=1000.0, "Encoches", "Fingers"),
            (&mut o.tightness_mm, -1.0..=1.0, "Serrage", "Tightness"),
        ] {
            let name = lang.t(fr, en);
            row(ui, name, |ui| {
                length(ui, unit, value, range, name);
                ui.weak(unit.name());
            });
        }
    });
    ui.checkbox(&mut o.lid, lang.t("Avec couvercle", "With a lid"));
    let text = lang.t(
        "Mesurez l'épaisseur réelle de la plaque. Si l'assemblage flotte, réglez le trait de coupe du calque, ou montez le serrage de 0,05 mm à la fois.",
        "Measure the real thickness of the sheet. If the joints are loose, set the kerf of the layer, or raise the tightness by 0.05 mm at a time.",
    );
    note(ui, text);
    let command = match panels(o) {
        Ok(list) => {
            let name = |side| side_name(side, lang).to_owned();
            lay_out(&list, &w.project.bed, layer, name)
        }
        Err(e) => {
            warn(ui, &e.explain(lang));
            strong_button(ui, false, lang.t("Créer", "Create"));
            return;
        }
    };
    if let Command::AddShapes { shapes } = &command {
        let paths: Vec<BezPath> = shapes
            .iter()
            .map(|s| Affine::new(s.transform) * s.kind.local_path())
            .collect();
        let bed = w.project.bed.rect();
        let bounds = paths.iter().fold(bed, |b, p| b.union(p.bounding_box()));
        let (painter, _, place) = page(ui, 190.0, bounds);
        let stroke = Stroke::new(1.2, theme::CYAN);
        for line in paths.iter().flat_map(|p| flatten(p, 0.05)) {
            let line = line.points.iter().map(|p| place(p.x, p.y)).collect();
            painter.add(egui::Shape::closed_line(line, stroke));
        }
        if bounds != bed {
            let text = lang.t(
                "Les pièces dépassent du plateau. Essayez ensuite le placement automatique.",
                "The panels do not fit on the bed. Try the automatic nesting afterwards.",
            );
            warn(ui, text);
        }
    }
    if strong_button(ui, true, lang.t("Créer", "Create")).clicked() {
        finish(state, w, Dialog::BoxMaker, command);
    }
}

#[derive(Default)]
pub struct NestForm {
    options: NestOptions,
    /// Project revision when the work began, then its result.
    task: Background<(u64, Result<Nesting, CommandError>)>,
}

impl NestForm {
    pub fn is_busy(&self) -> bool {
        self.task.is_busy()
    }
}

pub fn nest_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let text = match (state.selection.len(), lang) {
        (0, _) => lang
            .t(
                "Toutes les formes de la page seront rangées.",
                "All the shapes of the page will be arranged.",
            )
            .to_owned(),
        (n, Lang::Fr) => format!("Formes à ranger : {n}. Les autres ne bougent pas."),
        (n, Lang::En) => format!("Shapes to arrange: {n}. The others stay in place."),
    };
    ui.add(egui::Label::new(text).wrap());
    let f = &mut state.dialogs.nest;
    form("nest").show(ui, |ui| {
        let name = lang.t("Espace entre pièces", "Gap between parts");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.options.spacing_mm, 0.0..=100.0, name)
        });
        let name = lang.t("Marge du plateau", "Bed margin");
        row(ui, name, |ui| {
            length(ui, unit, &mut f.options.margin_mm, 0.0..=500.0, name)
        });
    });
    let label = lang.t(
        "Tourner les pièces par quarts",
        "Turn the parts by quarters",
    );
    ui.checkbox(&mut f.options.rotate, label);
    let text = lang.t(
        "Les formes posées l'une sur l'autre restent ensemble : une plaque garde ses trous et son texte. Décochez la rotation si le fil du bois compte.",
        "Shapes on top of each other stay together: a plate keeps its holes and its text. Clear the rotation if the wood grain matters.",
    );
    note(ui, text);
    let busy = f.is_busy();
    let options = f.options;
    ui.horizontal(|ui| {
        if strong_button(ui, !busy, lang.t("Ranger", "Arrange")).clicked() {
            let revision = w.registry.revision();
            let (project, ids) = (w.project.clone(), state.selection.clone());
            state
                .dialogs
                .nest
                .task
                .start(ui.ctx(), move || (revision, nest(&project, &ids, &options)));
        }
        if busy {
            ui.spinner();
        }
    });
}

/// Takes the arrangement, if it is ready.
pub fn receive_nesting(state: &mut State, w: &mut Workspace) {
    let Some((revision, result)) = state.dialogs.nest.task.poll() else {
        return;
    };
    let nesting = match result {
        Ok(nesting) => nesting,
        Err(e) => return state.problem(&e),
    };
    if revision != w.registry.revision() {
        let text = state.t(
            "Le projet a changé pendant le calcul. Relancez le placement.",
            "The project changed meanwhile. Start the nesting again.",
        );
        return state.toast(Tone::Bad, text);
    }
    if state.run(w, nesting.command).is_none() {
        return;
    }
    state.dialogs.close(Dialog::Nest);
    let (parts, out) = (nesting.parts, nesting.outside);
    let (tone, text) = match (out, state.lang()) {
        (0, Lang::Fr) => (Tone::Good, format!("Pièces rangées : {parts}")),
        (0, Lang::En) => (Tone::Good, format!("Parts arranged: {parts}")),
        (_, Lang::Fr) => (
            Tone::Bad,
            format!("Plateau plein : {out} pièces sur {parts} sont posées à sa droite."),
        ),
        (_, Lang::En) => (
            Tone::Bad,
            format!("The bed is full: {out} of {parts} parts are at its right."),
        ),
    };
    state.toast(tone, text);
}

pub fn rotary_window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    let r = &mut w.settings.rotary;
    let label = lang.t(
        "Rotatif branché à la place de Y",
        "Rotary plugged in place of Y",
    );
    ui.checkbox(&mut r.enabled, label);
    let kind_name = |kind| match kind {
        RotaryKind::Chuck => lang.t("Mandrin", "Chuck"),
        RotaryKind::Rollers => lang.t("Rouleaux", "Rollers"),
    };
    form("rotary").show(ui, |ui| {
        row(ui, "Type", |ui| {
            combo(ui, "rotary-kind", "Type", 120.0, kind_name(r.kind), |ui| {
                for kind in [RotaryKind::Chuck, RotaryKind::Rollers] {
                    ui.selectable_value(&mut r.kind, kind, kind_name(kind));
                }
            });
        });
        let field = |ui: &mut Ui, name: &str, value: &mut f64| {
            row(ui, name, |ui| {
                length(ui, unit, value, 0.5..=10_000.0, name);
                ui.weak(unit.name());
            });
        };
        let name = lang.t("Diamètre de l'objet", "Object diameter");
        field(ui, name, &mut r.object_diameter_mm);
        if r.kind == RotaryKind::Rollers {
            let name = lang.t("Diamètre des rouleaux", "Roller diameter");
            field(ui, name, &mut r.roller_diameter_mm);
        }
        let name = match r.kind {
            RotaryKind::Chuck => lang.t("Y pour un tour de mandrin", "Y for one chuck turn"),
            RotaryKind::Rollers => lang.t("Y pour un tour de rouleau", "Y for one roller turn"),
        };
        field(ui, name, &mut r.travel_per_turn_mm);
    });
    ui.checkbox(&mut r.reversed, lang.t("Sens inverse", "Other direction"));
    let text = lang.t(
        "Hauteur de dessin pour un tour d'objet :",
        "Drawing height for one turn of the object:",
    );
    let around = unit.show(r.circumference_mm());
    let digits = unit.decimals();
    ui.label(format!("{text} {around:.digits$} {}", unit.name()));
    let turn = r.travel_per_turn_mm * if r.reversed { -1.0 } else { 1.0 };
    let speed = state
        .settings
        .jog_speed_mm_min
        .min(w.settings.max_speed_mm_min);
    let idle = w.settings.rotary.enabled && *w.controller.state() == ControllerState::Idle;
    let button = egui::Button::new(lang.t("Tester un tour", "Test one turn"));
    if ui.add_enabled(idle, button).clicked()
        && let Err(e) = w.controller.jog_by(0.0, turn, speed)
    {
        state.problem(&e);
    }
    let text = lang.t(
        "Faites une marque, puis testez : le mandrin ou le rouleau doit faire un tour exact. Sinon, corrigez la valeur Y. Le travail part de la position de la tête, et la prise d'origine est bloquée.",
        "Make a mark, then test: the chuck or roller must turn exactly once. If not, change the Y value. Jobs start from the head position, and homing is blocked.",
    );
    note(ui, text);
}
