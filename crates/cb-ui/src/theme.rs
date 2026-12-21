//! The CutBeam look, completed with the style of the docked panels.

pub use cb_brand::theme::*;
use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};

pub fn dock_style(style: &egui::Style) -> egui_dock::Style {
    let mut dock = egui_dock::Style::from_egui(style);
    dock.tab_bar.bg_fill = BACKGROUND;
    dock.tab_bar.hline_color = CYAN;
    dock.tab_bar.height = 26.0;
    dock.tab_bar.corner_radius = CornerRadius::ZERO;
    let corners = CornerRadius {
        nw: 3,
        ne: 3,
        sw: 0,
        se: 0,
    };
    for active in [
        &mut dock.tab.active,
        &mut dock.tab.focused,
        &mut dock.tab.active_with_kb_focus,
        &mut dock.tab.focused_with_kb_focus,
    ] {
        active.bg_fill = CYAN;
        active.text_color = Color32::WHITE;
        active.outline_color = CYAN;
        active.corner_radius = corners;
    }
    for other in [
        &mut dock.tab.inactive,
        &mut dock.tab.hovered,
        &mut dock.tab.inactive_with_kb_focus,
    ] {
        other.bg_fill = RAISED;
        other.text_color = TEXT;
        other.outline_color = BORDER;
        other.corner_radius = corners;
    }
    dock.tab.hovered.bg_fill = HOVER;
    dock.tab.tab_body.bg_fill = PANEL;
    dock.tab.tab_body.stroke = Stroke::NONE;
    dock.tab.tab_body.corner_radius = CornerRadius::ZERO;
    dock.tab.tab_body.inner_margin = Margin::same(6);
    dock.separator.width = 4.0;
    dock.separator.color_idle = BACKGROUND;
    dock.separator.color_hovered = CYAN;
    dock.separator.color_dragged = CYAN_BRIGHT;
    dock
}
