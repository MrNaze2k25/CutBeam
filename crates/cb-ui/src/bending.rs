//! The window that makes slits for wood that bends.

use crate::actions::Dialog;
use crate::dialogs::finish;
use crate::i18n::{Explain, Lang};
use crate::making::{note, page, warn};
use crate::state::State;
use crate::theme;
use crate::widgets::{Number, form, length, number, row, strong_button};
use cb_core::geom::flatten;
use cb_core::hinge::{HingeError, HingeOptions, HingeStyle, hinge};
use cb_core::kurbo::{Point, Rect, Shape as _, Vec2};
use cb_core::{Command, CutMode, NewShape};
use cb_mcp::Workspace;
use eframe::egui::{self, Stroke, Ui};

/// Height of the two small views.
const VIEW: f32 = 140.0;

pub struct HingeForm {
    pub options: HingeOptions,
    /// Draw the plate around the slits too.
    plate: bool,
    /// Size of that plate, across the slits.
    plate_mm: f64,
}

impl Default for HingeForm {
    fn default() -> Self {
        Self {
            options: HingeOptions::default(),
            plate: true,
            plate_mm: 160.0,
        }
    }
}

impl Explain for HingeError {
    fn explain(&self, lang: Lang) -> String {
        match (lang, self) {
            (Lang::En, e) => e.to_string(),
            (Lang::Fr, Self::BadValue(name)) => format!("Valeur invalide : {name}."),
            (Lang::Fr, Self::TooNarrow) => "La pièce est trop étroite pour cette épaisseur.".into(),
            (Lang::Fr, Self::TooMany) => "Trop de fentes : réduisez le rayon ou la taille.".into(),
        }
    }
}

/// Seen from the side: two flat ends and the bend.
fn side_view(ui: &mut Ui, o: &HingeOptions) {
    let angle = o.angle_deg.to_radians();
    let radius = o.radius_mm + o.thickness_mm / 2.0;
    let flat = (radius * 0.8).max(10.0);
    let steps = 48;
    let mut at = Point::ZERO;
    let mut middle = vec![at];
    let mut heading = -angle / 2.0;
    at += Vec2::from_angle(heading) * flat;
    middle.push(at);
    for _ in 0..steps {
        heading += angle / f64::from(steps);
        at += Vec2::from_angle(heading - angle / f64::from(steps) / 2.0)
            * (radius * angle / f64::from(steps));
        middle.push(at);
    }
    middle.push(at + Vec2::from_angle(heading) * flat);
    let bounds = middle
        .iter()
        .fold(Rect::from_points(middle[0], middle[0]), |r, p| {
            r.union_pt(*p)
        });
    let bounds = bounds.inflate(o.thickness_mm, o.thickness_mm);
    let (painter, sheet, place) = page(ui, VIEW, bounds);
    let scale = f64::from(sheet.width()) / bounds.width();
    let width = ((o.thickness_mm * scale) as f32).max(2.0);
    let line = middle.iter().map(|p| place(p.x, p.y)).collect();
    let wood = egui::Color32::from_rgb(0xC8, 0x96, 0x5A);
    painter.add(egui::Shape::line(line, Stroke::new(width, wood)));
}

/// Takes the size and the place of the selection.
pub fn prepare(state: &mut State, w: &Workspace) {
    let o = &mut state.dialogs.hinge.options;
    o.thickness_mm = state.settings.sheet_mm;
    let kerf = w.project.layer(state.layer).map_or(0.0, |l| l.kerf_mm);
    if kerf > 0.01 {
        o.kerf_mm = kerf;
    }
    // The plate of a small machine must fit on it.
    let room = (w.project.bed.width_mm - 10.0).max(10.0);
    state.dialogs.hinge.plate_mm = state.dialogs.hinge.plate_mm.min(room);
    if let Some(b) = state.selection_bounds(w) {
        let o = &mut state.dialogs.hinge.options;
        o.width_mm = if o.flat { b.width() } else { b.height() }.clamp(1.0, 5000.0);
    }
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(430.0);
    let selected = state.selection_bounds(w);
    let f = &mut state.dialogs.hinge;
    let o = &mut f.options;
    form("hinge").show(ui, |ui| {
        let name = lang.t("Épaisseur de la plaque", "Sheet thickness");
        row(ui, name, |ui| {
            if length(ui, unit, &mut o.thickness_mm, 0.1..=50.0, name) {
                state.settings.sheet_mm = o.thickness_mm;
            }
            ui.weak(unit.name());
        });
        let name = lang.t("Angle du pli", "Angle of the bend");
        row(ui, name, |ui| {
            let look = Number {
                range: 1.0..=360.0,
                speed: 1.0,
                decimals: 0,
                suffix: "°",
            };
            number(ui, &mut o.angle_deg, look, name);
            for angle in [90.0, 180.0] {
                ui.selectable_value(&mut o.angle_deg, angle, format!("{angle:.0}°"));
            }
        });
        let name = lang.t("Rayon intérieur", "Inside radius");
        row(ui, name, |ui| {
            length(ui, unit, &mut o.radius_mm, 0.0..=5000.0, name);
            ui.weak(unit.name());
        });
        row(
            ui,
            lang.t("Sens des fentes", "Direction of the slits"),
            |ui| {
                let before = o.flat;
                ui.selectable_value(&mut o.flat, false, lang.t("De bas en haut", "Upright"));
                ui.selectable_value(&mut o.flat, true, lang.t("De gauche à droite", "Sideways"));
                if let Some(b) = selected.filter(|_| before != o.flat) {
                    let size = if o.flat { b.width() } else { b.height() };
                    o.width_mm = size.clamp(1.0, 5000.0);
                }
            },
        );
        let name = lang.t("Largeur de la pièce", "Width of the part");
        row(ui, name, |ui| {
            length(ui, unit, &mut o.width_mm, 1.0..=5000.0, name);
            ui.weak(unit.name());
        });
        let name = lang.t("Largeur du trait", "Width of the cut");
        row(ui, name, |ui| {
            length(ui, unit, &mut o.kerf_mm, 0.01..=5.0, name);
            ui.weak(unit.name());
        });
        row(ui, lang.t("Motif", "Pattern"), |ui| {
            let list = [
                (HingeStyle::Straight, "Droit", "Straight"),
                (HingeStyle::Wave, "Vagues", "Waves"),
            ];
            for (style, fr, en) in list {
                ui.selectable_value(&mut o.style, style, lang.t(fr, en));
            }
        });
        if selected.is_none() {
            let name = lang.t("Dessiner aussi la plaque", "Draw the plate too");
            row(ui, name, |ui| {
                call(ui, &mut f.plate, name);
                if f.plate {
                    let name = lang.t("Longueur de la plaque", "Length of the plate");
                    length(ui, unit, &mut f.plate_mm, 1.0..=5000.0, name);
                    ui.weak(unit.name());
                }
            });
        }
    });
    let made = match hinge(o) {
        Ok(made) => made,
        Err(e) => {
            warn(ui, &e.explain(lang));
            strong_button(ui, false, lang.t("Créer", "Create"));
            return;
        }
    };
    // Side by side, so that the window fits on a small screen.
    ui.columns(2, |sides| {
        let view = made.path.bounding_box();
        let (painter, _, place) = page(&mut sides[0], VIEW, view.inflate(2.0, 2.0));
        let stroke = Stroke::new(1.0, theme::CYAN);
        for line in flatten(&made.path, 0.05) {
            let line = line.points.iter().map(|p| place(p.x, p.y)).collect();
            painter.add(egui::Shape::line(line, stroke));
        }
        side_view(&mut sides[1], o);
    });
    let show = |mm: f64| format!("{:.1} {}", unit.show(mm), unit.name());
    let (long, metres) = (show(made.length_mm), made.cut_mm / 1000.0);
    ui.label(match lang {
        Lang::Fr => format!(
            "Zone souple : {long}, {} rangées, {metres:.1} m à couper.",
            made.rows
        ),
        Lang::En => format!(
            "Bending part: {long}, {} rows, {metres:.1} m to cut.",
            made.rows
        ),
    });
    if made.min_radius_mm > o.radius_mm + 0.05 {
        let radius = made.min_radius_mm.ceil();
        let (text, name) = match lang {
            Lang::Fr => (
                format!(
                    "Trop serré : le bois peut casser. Rayon conseillé : {} ou plus.",
                    show(radius)
                ),
                "Prendre ce rayon",
            ),
            Lang::En => (
                format!(
                    "Too tight: the wood may break. Advised radius: {} or more.",
                    show(radius)
                ),
                "Use this radius",
            ),
        };
        warn(ui, &text);
        if ui.button(name).clicked() {
            o.radius_mm = radius;
        }
    }
    let extent = made.length_mm;
    if let Some(b) = selected {
        let room = if o.flat { b.height() } else { b.width() };
        if extent > room {
            let text = lang.t(
                "Les fentes dépassent de la forme sélectionnée.",
                "The slits go out of the selected shape.",
            );
            warn(ui, text);
        }
    } else if f.plate && f.plate_mm < extent {
        let text = lang.t(
            "La plaque est plus courte que la zone souple.",
            "The plate is shorter than the bending part.",
        );
        warn(ui, text);
    }
    let cut = w.project.layer(state.layer);
    if cut.is_some_and(|l| l.mode != CutMode::Line || !l.is_burned()) {
        let text = match lang {
            Lang::Fr => format!("{} n'est pas un calque de découpe.", state.layer),
            Lang::En => format!("{} is not a cutting layer.", state.layer),
        };
        warn(ui, &text);
    }
    note(
        ui,
        lang.t(
            "Essayez d'abord sur une chute : tous les bois ne plient pas pareil. Pliez doucement, le contreplaqué fin est le plus facile.",
            "Try on a scrap piece first: every wood bends in its own way. Bend slowly; thin plywood is the easiest.",
        ),
    );
    let (flat, width, plate) = (o.flat, o.width_mm, f.plate.then_some(f.plate_mm));
    if strong_button(ui, true, lang.t("Créer", "Create")).clicked() {
        let center = selected.map_or(state.view.center, |b| b.center());
        let mut slits = made.shape(state.layer, center);
        slits.name = lang.t("Bois pliable", "Living hinge").into();
        let mut shapes = vec![slits];
        if let Some(size) = plate.filter(|_| selected.is_none()) {
            let (x, y) = if flat { (width, size) } else { (size, width) };
            let corner = center - Vec2::new(x, y) / 2.0;
            shapes.push(NewShape::rect(state.layer, corner.x, corner.y, x, y));
        }
        finish(state, w, Dialog::Hinge, Command::AddShapes { shapes });
    }
}

/// Box without a text of its own.
fn call(ui: &mut Ui, value: &mut bool, name: &str) {
    let response = ui.checkbox(value, "");
    crate::widgets::call_it(&response, name);
}
