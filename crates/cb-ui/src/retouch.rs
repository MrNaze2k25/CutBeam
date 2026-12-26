//! The brush: burning again only the places painted by the user.

use crate::actions::{Action, Tool};
use crate::i18n::Lang;
use crate::jobs::duration_text;
use crate::state::State;
use crate::theme;
use crate::widgets::{Number, number, whole};
use cb_cam::{Stroke as Paint, TouchUp};
use cb_core::kurbo::Point;
use eframe::egui::{
    self, Color32, CursorIcon, Painter, PointerButton, Pos2, Response, RichText, Shape, Stroke, Ui,
};

pub const RADIUS_MM: std::ops::RangeInclusive<f64> = 0.5..=100.0;

pub struct Brush {
    pub strokes: Vec<Paint>,
    pub radius_mm: f64,
    pub cuts_only: bool,
    pub passes: u32,
    /// Changes with the strokes and the settings.
    pub revision: u64,
    painting: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            radius_mm: 4.0,
            cuts_only: true,
            passes: 1,
            revision: 0,
            painting: false,
        }
    }
}

impl Brush {
    pub fn is_on(&self) -> bool {
        !self.strokes.is_empty()
    }

    pub fn touch_up(&self) -> Option<TouchUp> {
        self.is_on().then(|| TouchUp {
            strokes: self.strokes.clone(),
            cuts_only: self.cuts_only,
            passes: Some(self.passes),
        })
    }

    pub fn clear(&mut self) {
        self.strokes.clear();
        self.painting = false;
        self.revision += 1;
    }
}

/// Paints while the button is held. Ctrl removes the strokes it meets.
pub fn tool(ui: &Ui, state: &mut State, response: &Response, pointer: Pos2, origin: Pos2) {
    if response.contains_pointer() {
        // The brush is drawn instead.
        ui.set_cursor_icon(CursorIcon::None);
    }
    let here = state.view.to_bed(pointer);
    let erase = ui.input(|i| i.modifiers.command);
    let brush = &mut state.job.brush;
    let radius = brush.radius_mm;
    let held = response.dragged_by(PointerButton::Primary);
    if erase {
        if held || response.clicked() {
            let before = brush.strokes.len();
            brush.strokes.retain(|s| !s.touches(here, radius));
            if brush.strokes.len() != before {
                brush.revision += 1;
            }
        }
        brush.painting = false;
        return;
    }
    if response.drag_started_by(PointerButton::Primary) {
        let start = state.view.to_bed(origin);
        brush.strokes.push(Paint::new(start, radius));
        brush.painting = true;
        brush.revision += 1;
    } else if response.clicked() {
        brush.strokes.push(Paint::new(here, radius));
        brush.revision += 1;
    }
    if held
        && brush.painting
        && let Some(stroke) = brush.strokes.last_mut()
    {
        let count = stroke.points.len();
        stroke.extend(here);
        if stroke.points.len() != count {
            brush.revision += 1;
        }
    }
    if response.drag_stopped() {
        brush.painting = false;
    }
}

/// The painted places, under the drawing. One plain colour, so that strokes
/// do not darken where they cross.
pub fn draw_under(painter: &Painter, state: &State) {
    let color = Color32::from_rgb(0xFF, 0xE3, 0xAE);
    for stroke in &state.job.brush.strokes {
        let width = (stroke.radius_mm * state.view.scale) as f32;
        let points: Vec<Pos2> = stroke
            .points
            .iter()
            .map(|p| state.view.to_screen(*p))
            .collect();
        for p in &points {
            painter.circle_filled(*p, width, color);
        }
        if points.len() > 1 {
            painter.add(Shape::line(points, Stroke::new(width * 2.0, color)));
        }
    }
}

/// In red what the laser will burn again, and the brush itself.
pub fn draw(painter: &Painter, state: &State) {
    let brush = &state.job.brush;
    if brush.is_on()
        && !state.estimates.is_late()
        && let Some(Ok(estimate)) = state.estimates.summary().map(|s| &s.job)
    {
        let ink = Stroke::new(3.0, theme::RED);
        for [a, b] in &estimate.burnt_lines {
            let place = |p: &Point| state.view.to_screen(*p);
            painter.line_segment([place(a), place(b)], ink);
        }
    }
    if state.tool == Tool::Retouch
        && let Some(cursor) = state.canvas.cursor
    {
        let radius = (brush.radius_mm * state.view.scale) as f32;
        let at = state.view.to_screen(cursor);
        painter.circle_stroke(at, radius, Stroke::new(3.0, Color32::from_white_alpha(170)));
        painter.circle_stroke(at, radius, Stroke::new(1.5, theme::BACKGROUND));
    }
}

/// Settings of the brush, beside the hint of the tool.
pub fn options(ui: &mut Ui, state: &mut State) {
    let lang = state.lang();
    let brush = &mut state.job.brush;
    let before = (brush.cuts_only, brush.passes);
    let name = lang.t("Taille", "Size");
    ui.label(name);
    let mut size = brush.radius_mm * 2.0;
    let look = Number {
        range: RADIUS_MM.start() * 2.0..=RADIUS_MM.end() * 2.0,
        speed: 0.2,
        decimals: 1,
        suffix: " mm",
    };
    if number(ui, &mut size, look, name) {
        brush.radius_mm = size / 2.0;
    }
    ui.label("Passes");
    whole(ui, &mut brush.passes, 1..=50, "Passes");
    let label = lang.t("Découpes seulement", "Cuts only");
    ui.checkbox(&mut brush.cuts_only, label);
    if before != (brush.cuts_only, brush.passes) {
        brush.revision += 1;
    }
    let clear = egui::Button::new(lang.t("Effacer", "Clear"));
    if ui.add_enabled(brush.is_on(), clear).clicked() {
        brush.clear();
    }
}

/// Says that the next job is only a touch-up. Forgetting it would leave most
/// of a new drawing unburnt.
pub fn banner(ui: &mut Ui, state: &mut State) {
    if !state.job.brush.is_on() {
        return;
    }
    let lang = state.lang();
    egui::Frame::new()
        .stroke(Stroke::new(1.0, theme::AMBER))
        .corner_radius(theme::ROUNDING)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = lang.t(
                "Retouche : zone peinte seule",
                "Touch-up: painted area only",
            );
            ui.label(RichText::new(title).color(theme::AMBER).strong());
            let text = lang.t(
                "Ne bougez ni la pièce ni l'origine depuis le premier passage.",
                "Do not move the part or the origin since the first pass.",
            );
            ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
            ui.horizontal(|ui| {
                if ui.button(lang.t("Peindre", "Paint")).clicked() {
                    state.ask(Action::Tool(Tool::Retouch));
                }
                let name = lang.t("Revenir au travail entier", "Back to the whole job");
                if ui.button(name).clicked() {
                    state.job.brush.clear();
                }
            });
        });
    ui.add_space(4.0);
}

/// Reminder shown before the machine starts.
pub fn summary(state: &State, seconds: f64) -> Option<String> {
    if !state.job.brush.is_on() {
        return None;
    }
    let time = duration_text(seconds);
    Some(match state.lang() {
        Lang::Fr => format!(
            "Retouche : seule la zone peinte sera brûlée ({time}). La pièce et l'origine ne doivent pas avoir bougé."
        ),
        Lang::En => format!(
            "Touch-up: only the painted area is burnt ({time}). The part and the origin must not have moved."
        ),
    })
}
