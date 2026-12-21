//! The CutBeam sign.

use crate::theme;
use egui::{Painter, Pos2, Rect, Stroke, vec2};

/// The CutBeam sign, a ring opened by a beam that reaches its center.
mod sign {
    pub const CENTER: (f32, f32) = (0.44, 0.56);
    pub const RADIUS: f32 = 0.32;
    pub const WIDTH: f32 = 0.13;
    /// Far end of the beam.
    pub const SOURCE: (f32, f32) = (0.95, 0.05);
    pub const BEAM: f32 = 0.11;
    /// Half of the opening, in degrees, around the beam.
    pub const OPENING: f32 = 34.0;
}

pub fn paint_logo(painter: &Painter, rect: Rect) {
    paint_logo_cut(painter, rect, 1.0);
}

/// The sign with only a part of its ring, as if the beam was cutting it.
pub fn paint_logo_cut(painter: &Painter, rect: Rect, done: f32) {
    let size = rect.width();
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * size;
    let (x, y) = sign::CENTER;
    let done = done.clamp(0.0, 1.0);
    let on_ring = |part: f32| {
        let from = -45.0 + sign::OPENING;
        let a = (from + (360.0 - 2.0 * sign::OPENING) * part).to_radians();
        at(x + sign::RADIUS * a.cos(), y + sign::RADIUS * a.sin())
    };
    let ring = |to: f32| -> Vec<Pos2> { (0..=60).map(|i| on_ring(to * i as f32 / 60.0)).collect() };
    let beam = Stroke::new(sign::BEAM * size, theme::CYAN_BRIGHT);
    let (sx, sy) = sign::SOURCE;
    if done >= 1.0 {
        painter.line(ring(1.0), Stroke::new(sign::WIDTH * size, theme::TEXT));
        painter.line_segment([at(sx, sy), at(x, y)], beam);
        painter.circle_filled(at(x, y), sign::BEAM * size * 0.9, theme::CYAN_BRIGHT);
        return;
    }
    painter.line(ring(1.0), Stroke::new(sign::WIDTH * size, theme::RAISED));
    if done > 0.0 {
        painter.line(ring(done), Stroke::new(sign::WIDTH * size, theme::TEXT));
    }
    let head = on_ring(done);
    let thin = Stroke::new(sign::BEAM * size * 0.35, theme::CYAN_BRIGHT);
    painter.line_segment([at(sx, sy), head], thin);
    painter.circle_filled(head, sign::BEAM * size * 0.6, theme::CYAN_BRIGHT);
}

/// The sign on a rounded dark tile, for the window, the task bar and files.
pub fn logo_pixels(size: u32) -> egui::IconData {
    let center = vec2(sign::CENTER.0, sign::CENTER.1);
    let source = vec2(sign::SOURCE.0, sign::SOURCE.1);
    let color = |x: f32, y: f32| {
        let p = vec2(x, y);
        let from_center = p - center;
        let beam = source - center;
        let t = (from_center.dot(beam) / beam.length_sq()).clamp(0.0, 1.0);
        let on_beam = (from_center - beam * t).length() < sign::BEAM / 2.0;
        let on_ring = (from_center.length() - sign::RADIUS).abs() < sign::WIDTH / 2.0;
        let away = (from_center.angle() - beam.angle()).to_degrees().abs();
        let away = away.min(360.0 - away);
        if on_beam || from_center.length() < sign::BEAM * 0.9 {
            theme::CYAN_BRIGHT
        } else if on_ring && away > sign::OPENING {
            theme::TEXT
        } else {
            theme::BACKGROUND
        }
    };
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for row in 0..size {
        for column in 0..size {
            // Nine samples per pixel smooth the edges.
            let mut sum = [0u32; 3];
            for i in 0..9 {
                let part = |cell: u32, n: u32| (cell as f32 + (n as f32 + 0.5) / 3.0) / size as f32;
                let c = color(part(column, i % 3), part(row, i / 3));
                for (s, v) in sum.iter_mut().zip([c.r(), c.g(), c.b()]) {
                    *s += u32::from(v);
                }
            }
            // An average of bytes is a byte.
            rgba.extend(sum.map(|s| (s / 9) as u8));
            rgba.push(tile_alpha(column, row, size));
        }
    }
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

/// Opacity of a pixel of the tile, zero outside its round corners.
fn tile_alpha(column: u32, row: u32, size: u32) -> u8 {
    let size = size as f32;
    let radius = size * 0.2;
    let from_middle = |v: u32| (v as f32 + 0.5 - size / 2.0).abs() - (size / 2.0 - radius);
    let corner = vec2(from_middle(column).max(0.0), from_middle(row).max(0.0));
    // One pixel of transition smooths the edge.
    ((radius - corner.length() + 0.5).clamp(0.0, 1.0) * 255.0) as u8
}
