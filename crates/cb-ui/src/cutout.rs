//! The window that takes the background off a photo.

use crate::actions::Dialog;
use crate::i18n::Lang;
use crate::jobs::Background;
use crate::making::{note, page, selected_picture, warn};
use crate::models::{layer_commands, layers};
use crate::state::State;
use crate::theme;
use crate::widgets::{call_it, length, strong_button};
use cb_core::cutout::{Mark, Tint, contour, cut_out};
use cb_core::kurbo::Rect;
use cb_core::{Command, ImageData, NewShape, ShapeId, ShapeKind};
use cb_mcp::Workspace;
use eframe::egui::{
    self, Color32, ColorImage, CursorIcon, PointerButton, Sense, Stroke, TextureHandle, Ui, pos2,
    vec2,
};
use std::sync::Arc;

/// Side of the view.
const VIEW_PX: u32 = 700;
/// Photos whose colours are remembered.
const MOST: usize = 12;

/// Colours of the photos opened since the start. The project has only grays,
/// and colours make the subject easier to find.
#[derive(Default)]
pub struct Colors(Vec<(Arc<Vec<u8>>, Arc<Tint>)>);

impl Colors {
    pub fn remember(&mut self, image: &ImageData, tint: Tint) {
        if self.0.len() >= MOST {
            self.0.remove(0);
        }
        self.0.push((Arc::clone(&image.pixels), Arc::new(tint)));
    }

    fn of(&self, image: &ImageData) -> Option<Arc<Tint>> {
        let known = self.0.iter().find(|(p, _)| Arc::ptr_eq(p, &image.pixels));
        known.map(|(_, tint)| Arc::clone(tint))
    }
}

struct Cut {
    /// Number of the correction it follows.
    step: u64,
    mask: Vec<u8>,
    view: ColorImage,
}

pub struct CutoutForm {
    /// Picture in the window.
    photo: Option<(ShapeId, Arc<Vec<u8>>)>,
    marks: Vec<Mark>,
    /// Changes with the strokes.
    step: u64,
    keep: bool,
    /// Part of the width of the photo.
    radius: f32,
    painting: bool,
    task: Background<Cut>,
    done: Option<(u64, Vec<u8>, TextureHandle)>,
    outline: bool,
    distance_mm: f64,
}

impl Default for CutoutForm {
    fn default() -> Self {
        Self {
            photo: None,
            marks: Vec::new(),
            step: 1,
            keep: true,
            radius: 0.03,
            painting: false,
            task: Background::default(),
            done: None,
            outline: false,
            distance_mm: 2.0,
        }
    }
}

impl CutoutForm {
    /// The view follows the last stroke.
    pub fn is_ready(&self) -> bool {
        let current = self.done.as_ref().is_some_and(|d| d.0 == self.step);
        current && !self.task.is_busy()
    }

    fn change(&mut self) {
        self.step += 1;
    }
}

fn work(image: &ImageData, tint: Option<&Tint>, marks: &[Mark], step: u64) -> Cut {
    let mask = cut_out(image, tint, marks);
    let mut seen = ImageData {
        mask: None,
        ..image.clone()
    };
    seen.set_mask(Some(mask.clone()));
    let small = seen.reduced(VIEW_PX);
    let kept = |i: usize| small.mask.as_ref().map_or(255, |m| m[i]);
    let pixels = small.pixels.iter().enumerate().map(|(i, gray)| {
        // The background stays in sight, pale and red.
        let (gray, kept) = (f32::from(*gray), f32::from(kept(i)) / 255.0);
        let mix = |tone: f32| (gray * kept + (tone * 0.75 + gray * 0.25) * (1.0 - kept)) as u8;
        Color32::from_rgb(mix(255.0), mix(205.0), mix(205.0))
    });
    Cut {
        step,
        view: ColorImage::new(
            [small.width_px as usize, small.height_px as usize],
            pixels.collect(),
        ),
        mask,
    }
}

pub fn window(ui: &mut Ui, state: &mut State, w: &mut Workspace) {
    let lang = state.lang();
    let unit = state.unit();
    ui.set_width(520.0);
    let Some((id, image)) = selected_picture(state, w) else {
        return note(ui, lang.t("Sélectionnez une photo.", "Select a photo."));
    };
    let image = image.clone();
    let tint = state.colors.of(&image);
    let f = &mut state.dialogs.cutout;
    let same = f
        .photo
        .as_ref()
        .is_some_and(|(i, p)| *i == id && Arc::ptr_eq(p, &image.pixels));
    if !same {
        *f = CutoutForm {
            photo: Some((id, Arc::clone(&image.pixels))),
            step: f.step + 1,
            outline: f.outline,
            distance_mm: f.distance_mm,
            ..CutoutForm::default()
        };
    }
    if let Some(cut) = f.task.poll() {
        let options = egui::TextureOptions::LINEAR;
        let texture = ui.ctx().load_texture("cutout", cut.view, options);
        f.done = Some((cut.step, cut.mask, texture));
    }
    let current = f.done.as_ref().is_some_and(|d| d.0 == f.step);
    if !current && !f.painting && !f.task.is_busy() {
        let (image, marks, step) = (image.clone(), f.marks.clone(), f.step);
        let tint = tint.clone();
        f.task.start(ui.ctx(), move || {
            work(&image, tint.as_deref(), &marks, step)
        });
    }
    note(
        ui,
        lang.t(
            "En rouge pâle : ce qui ne sera pas gravé. Peignez un trait là où c'est faux, CutBeam refait le bord.",
            "Pale red: what will not be engraved. Paint a stroke where it is wrong, CutBeam finds the edge again.",
        ),
    );
    ui.horizontal(|ui| {
        ui.selectable_value(&mut f.keep, true, lang.t("Garder", "Keep"));
        ui.selectable_value(&mut f.keep, false, lang.t("Enlever", "Remove"));
        let name = lang.t("Pinceau", "Brush");
        ui.label(name);
        ui.spacing_mut().slider_width = 90.0;
        let slider = egui::Slider::new(&mut f.radius, 0.005..=0.15).show_value(false);
        call_it(&ui.add(slider), name);
        let some = !f.marks.is_empty();
        let undo = egui::Button::new(lang.t("Annuler le trait", "Undo the stroke"));
        if ui.add_enabled(some, undo).clicked() {
            f.marks.pop();
            f.change();
        }
        let again = egui::Button::new(lang.t("Recommencer", "Start again"));
        if ui.add_enabled(some, again).clicked() {
            f.marks.clear();
            f.change();
        }
        if !current {
            ui.spinner();
        }
    });
    let height = (ui.ctx().content_rect().height() - 330.0).clamp(180.0, 420.0);
    let (x, y) = (image.width_mm / 2.0, image.height_mm / 2.0);
    let (painter, sheet, _) = page(ui, height, Rect::new(-x, -y, x, y));
    let whole = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if let Some((_, _, texture)) = &f.done {
        painter.image(texture.id(), sheet, whole, Color32::WHITE);
    }
    paint(ui, f, sheet, &painter);
    ui.horizontal(|ui| {
        let name = lang.t(
            "Ajouter le contour à découper, à",
            "Add the outline to cut, at",
        );
        ui.checkbox(&mut f.outline, name);
        ui.add_enabled_ui(f.outline, |ui| {
            let name = lang.t("Distance du contour", "Distance of the outline");
            length(ui, unit, &mut f.distance_mm, 0.0..=50.0, name);
            ui.weak(unit.name());
        });
    });
    let empty = f
        .done
        .as_ref()
        .is_some_and(|d| !d.1.iter().any(|m| *m > 127));
    if empty && current {
        let text = lang.t(
            "Rien n'est gardé : peignez le sujet avec Garder.",
            "Nothing is kept: paint the subject with Keep.",
        );
        warn(ui, text);
    }
    let mut apply = false;
    let mut restore = false;
    ui.horizontal(|ui| {
        let ready = current && !empty;
        apply = strong_button(
            ui,
            ready,
            lang.t("Enlever le fond", "Remove the background"),
        )
        .clicked();
        if image.mask.is_some() {
            let label = lang.t("Remettre le fond", "Put the background back");
            restore = ui.button(label).clicked();
        }
    });
    if restore {
        let kind = ShapeKind::Image(ImageData {
            mask: None,
            ..image
        });
        if state.run(w, Command::SetShapeKind { id, kind }).is_some() {
            state.dialogs.close(Dialog::Cutout);
        }
        return;
    }
    if !apply {
        return;
    }
    let f = &mut state.dialogs.cutout;
    let Some((_, mask, _)) = f.done.take() else {
        return;
    };
    let (outline, distance) = (f.outline, f.distance_mm);
    let mut image = image;
    image.set_mask(Some(mask));
    let Some(shape) = w.project.shape(id) else {
        return;
    };
    let mut commands = Vec::new();
    if outline {
        // The picture may have been resized on the bed.
        let scale = shape.affine().determinant().abs().sqrt().max(1e-6);
        if let Some(path) = contour(&image, distance / scale) {
            let (cut, _) = layers(w);
            commands = layer_commands(state, w, cut, shape.layer);
            let mut line = NewShape::path(cut, path);
            line.transform = shape.transform;
            line.name = lang.t("Contour", "Outline").into();
            commands.push(Command::add(line));
        }
    }
    commands.push(Command::SetShapeKind {
        id,
        kind: ShapeKind::Image(image),
    });
    if state.run(w, Command::Batch { commands }).is_some() {
        state.dialogs.cutout = CutoutForm::default();
        state.dialogs.close(Dialog::Cutout);
        let text = match lang {
            Lang::Fr => "Fond enlevé. « Détourer » permet de le corriger ou de le remettre.",
            Lang::En => "Background removed. “Cut out” corrects it or puts it back.",
        };
        state.toast(crate::state::Tone::Good, text);
    }
}

/// Strokes on the photo.
fn paint(ui: &mut Ui, f: &mut CutoutForm, sheet: egui::Rect, painter: &egui::Painter) {
    let response = ui.interact(sheet, ui.scope_id().with("photo"), Sense::click_and_drag());
    let place = |p: egui::Pos2| {
        let at = (p - sheet.min) / sheet.size();
        [at.x, at.y]
    };
    let radius = f.radius * sheet.width();
    let pointer = response.interact_pointer_pos();
    if let Some(at) = pointer
        && (response.drag_started_by(PointerButton::Primary) || response.clicked())
    {
        let start = ui
            .input(|i| i.pointer.press_origin())
            .filter(|_| !response.clicked())
            .unwrap_or(at);
        f.marks.push(Mark {
            keep: f.keep,
            points: vec![place(start)],
            radius: f.radius,
        });
        f.painting = !response.clicked();
        f.change();
    }
    if f.painting
        && let (Some(at), Some(mark)) = (pointer, f.marks.last_mut())
    {
        let at = place(at);
        let last = mark.points.last().copied().unwrap_or(at);
        if (at[0] - last[0]).hypot(at[1] - last[1]) > 0.004 {
            mark.points.push(at);
        }
    }
    if response.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
        f.painting = false;
    }
    for mark in &f.marks {
        let color = if mark.keep { theme::GREEN } else { theme::RED };
        // The one being drawn is wide, the older ones only remind.
        let last = f.painting && std::ptr::eq(mark, f.marks.last().unwrap_or(mark));
        let width = if last {
            mark.radius * sheet.width() * 2.0
        } else {
            2.0
        };
        let color = if last {
            color.gamma_multiply(0.45)
        } else {
            color
        };
        let points: Vec<egui::Pos2> = mark
            .points
            .iter()
            .map(|p| sheet.min + vec2(p[0], p[1]) * sheet.size())
            .collect();
        if let [only] = points[..] {
            painter.circle_filled(only, (width / 2.0).max(3.0), color);
        } else {
            painter.line(points, Stroke::new(width, color));
        }
    }
    if let Some(at) = response.hover_pos() {
        ui.set_cursor_icon(CursorIcon::Crosshair);
        let color = if f.keep { theme::GREEN } else { theme::RED };
        painter.circle_stroke(at, radius, Stroke::new(1.5, color));
    }
}
