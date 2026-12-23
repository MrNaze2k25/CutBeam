//! Small building blocks shared by the bars, panels and windows.

use crate::settings::Unit;
use crate::theme;
use cb_core::{CutLayer, LayerId};
use eframe::egui::{
    self, Color32, DragValue, FontId, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    vec2,
};
use std::ops::RangeInclusive;

/// Length in the display unit. The value stays in millimetres.
pub fn length(
    ui: &mut Ui,
    unit: Unit,
    mm: &mut f64,
    range: RangeInclusive<f64>,
    name: &str,
) -> bool {
    let mut shown = unit.show(*mm);
    let before = shown;
    let range = unit.show(*range.start())..=unit.show(*range.end());
    let response = ui.add(
        DragValue::new(&mut shown)
            .range(range)
            .speed(unit.show(0.2))
            .max_decimals(unit.decimals())
            .update_while_editing(false),
    );
    named(&response, name);
    // Writing back an untouched value would add rounding errors.
    if shown != before {
        *mm = unit.read(shown);
        return true;
    }
    false
}

pub struct Number<'a> {
    pub range: RangeInclusive<f64>,
    pub speed: f64,
    pub decimals: usize,
    pub suffix: &'a str,
}

pub fn number(ui: &mut Ui, value: &mut f64, look: Number<'_>, name: &str) -> bool {
    let response = ui.add(
        DragValue::new(value)
            .range(look.range)
            .speed(look.speed)
            .max_decimals(look.decimals)
            .suffix(look.suffix)
            .update_while_editing(false),
    );
    named(&response, name);
    response.changed()
}

pub fn whole(ui: &mut Ui, value: &mut u32, range: RangeInclusive<u32>, name: &str) -> bool {
    let response = ui.add(
        DragValue::new(value)
            .range(range)
            .speed(0.1)
            .update_while_editing(false),
    );
    named(&response, name);
    response.changed()
}

/// Tooltip that also names the field for screen readers.
fn named(response: &Response, name: &str) {
    let name = name.to_owned();
    let enabled = response.enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::SpinButton, enabled, &name));
}

/// Keeps a label and its fields on one line of a wrapping toolbar.
pub fn together<R>(ui: &mut Ui, key: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    // The width is only known once drawn, so use the one of the last frame.
    let id = ui.make_persistent_id(("together", key));
    let known = ui.data(|d| d.get_temp::<f32>(id));
    if known.is_some_and(|w| w > ui.available_size_before_wrap().x) {
        ui.end_row();
    }
    let shown = ui.horizontal(content);
    let width = shown.response.rect.width();
    if known != Some(width) {
        ui.data_mut(|d| d.insert_temp(id, width));
        ui.ctx().request_discard("toolbar width");
    }
    shown.inner
}

/// Name read by screen readers, for fields that do not show one themselves.
pub fn call_it(response: &Response, name: &str) {
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(name));
}

/// Drop-down list.
pub fn combo<R>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    name: &str,
    width: f32,
    shown: impl Into<egui::WidgetText>,
    content: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let list = egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(shown)
        .show_ui(ui, content);
    call_it(&list.response, name);
    list
}

/// Label on the left, field on the right, aligned with the other rows of the
/// same [`egui::Grid`].
pub fn row<R>(ui: &mut Ui, label: &str, field: impl FnOnce(&mut Ui) -> R) -> R {
    ui.label(label);
    let result = ui.horizontal(field).inner;
    ui.end_row();
    result
}

pub fn form(id: &str) -> egui::Grid {
    egui::Grid::new(id).num_columns(2).spacing(vec2(12.0, 6.0))
}

/// Large button with its text in the middle, whatever the layout around.
pub fn large(ui: &mut Ui, enabled: bool, size: egui::Vec2, button: egui::Button<'_>) -> Response {
    let middle = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
    let button = button.min_size(size);
    ui.allocate_ui_with_layout(size, middle, |ui| ui.add_enabled(enabled, button))
        .inner
}

/// Main button of a window.
pub fn strong_button(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let button = egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong())
        .fill(theme::CYAN);
    ui.add_enabled(enabled, button)
}

/// Colour square with the layer name.
pub fn layer_chip(ui: &mut Ui, layer: &CutLayer, active: bool, size: egui::Vec2) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let label = if layer.name == layer.id.to_string() {
        layer.name.clone()
    } else {
        format!("{} {}", layer.id, layer.name)
    };
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, active, &label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 2.0, theme::rgb(layer.color));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            layer.id.to_string(),
            FontId::proportional(10.5),
            theme::ink_on(layer.color),
        );
        let edge = if active {
            Stroke::new(2.0, theme::CYAN_BRIGHT)
        } else if response.hovered() || response.has_focus() {
            Stroke::new(1.0, Color32::WHITE)
        } else {
            Stroke::new(1.0, theme::BORDER)
        };
        painter.rect_stroke(rect, 2.0, edge, StrokeKind::Inside);
    }
    response.on_hover_text(label)
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.5, color);
}

pub fn layer_combo(ui: &mut Ui, id: &str, layer: &mut LayerId) -> bool {
    let before = *layer;
    combo(ui, id, "Layer", 64.0, layer.to_string(), |ui| {
        for other in LayerId::all() {
            ui.selectable_value(layer, other, other.to_string());
        }
    });
    *layer != before
}
