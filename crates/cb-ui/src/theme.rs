//! Dark slate and laser cyan.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Visuals, vec2,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(0x1E, 0x22, 0x28);
pub const PANEL: Color32 = Color32::from_rgb(0x25, 0x2A, 0x32);
pub const FIELD: Color32 = Color32::from_rgb(0x16, 0x19, 0x1D);
pub const RAISED: Color32 = Color32::from_rgb(0x2F, 0x36, 0x40);
pub const HOVER: Color32 = Color32::from_rgb(0x3A, 0x43, 0x4F);
pub const BORDER: Color32 = Color32::from_rgb(0x3B, 0x43, 0x4E);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xED, 0xF3);
pub const MUTED: Color32 = Color32::from_rgb(0x9A, 0xA6, 0xB4);
/// Icons of buttons that cannot be used now.
pub const DISABLED: Color32 = Color32::from_rgb(0x62, 0x6C, 0x79);
pub const CYAN: Color32 = Color32::from_rgb(0x08, 0x91, 0xB2);
pub const CYAN_BRIGHT: Color32 = Color32::from_rgb(0x00, 0xA8, 0xC6);
pub const OFF_BED: Color32 = Color32::from_rgb(0x3A, 0x40, 0x4A);
pub const GREEN: Color32 = Color32::from_rgb(0x34, 0xB5, 0x70);
pub const RED: Color32 = Color32::from_rgb(0xE8, 0x5C, 0x54);
pub const AMBER: Color32 = Color32::from_rgb(0xE3, 0xA6, 0x3A);

pub const ROUNDING: CornerRadius = CornerRadius::same(3);

pub fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Black or white, whichever reads best on `color`.
pub fn ink_on([r, g, b]: [u8; 3]) -> Color32 {
    let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if light > 150.0 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// `text_size` is the size of normal text, in points.
pub fn apply(ctx: &egui::Context, high_contrast: bool, text_size: f32) {
    ctx.set_theme(egui::Theme::Dark);
    let (text, muted, border) = if high_contrast {
        (Color32::WHITE, Color32::from_rgb(0xC8, 0xD2, 0xDC), MUTED)
    } else {
        (TEXT, MUTED, BORDER)
    };
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, border);
    visuals.window_corner_radius = CornerRadius::same(5);
    visuals.window_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    visuals.menu_corner_radius = CornerRadius::same(4);
    visuals.extreme_bg_color = FIELD;
    visuals.faint_bg_color = Color32::from_rgb(0x2A, 0x30, 0x39);
    visuals.hyperlink_color = CYAN_BRIGHT;
    visuals.warn_fg_color = AMBER;
    visuals.error_fg_color = RED;
    visuals.weak_text_color = Some(muted);
    visuals.selection.bg_fill = CYAN;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, text);
    for (widget, fill, edge) in [
        (&mut visuals.widgets.inactive, RAISED, border),
        (&mut visuals.widgets.hovered, HOVER, CYAN_BRIGHT),
        (&mut visuals.widgets.active, CYAN, CYAN_BRIGHT),
        (&mut visuals.widgets.open, HOVER, CYAN),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, edge);
        widget.fg_stroke = Stroke::new(1.0, text);
        widget.corner_radius = ROUNDING;
        widget.expansion = 0.0;
    }
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.spacing.item_spacing = vec2(6.0, 5.0);
        style.spacing.button_padding = vec2(8.0, 3.0);
        style.spacing.interact_size.y = 22.0;
        style.spacing.window_margin = Margin::same(10);
        style.spacing.menu_margin = Margin::same(5);
        style.spacing.scroll.floating = false;
        style.spacing.scroll.bar_width = 8.0;
        style.interaction.selectable_labels = false;
        let font = |size| FontId::new(size, FontFamily::Proportional);
        style.text_styles = [
            (TextStyle::Small, font(text_size - 2.0)),
            (TextStyle::Body, font(text_size)),
            (TextStyle::Button, font(text_size)),
            (TextStyle::Heading, font(text_size + 4.0)),
            (
                TextStyle::Monospace,
                FontId::new(text_size - 0.5, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}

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
