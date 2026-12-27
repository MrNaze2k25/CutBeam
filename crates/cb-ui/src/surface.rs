//! Shows how a material looks once it is burnt.

use cb_cam::Dots;
use eframe::egui::{Color32, ColorImage};

/// Colours of a material, bare and fully burnt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    bare: [f32; 3],
    burnt: [f32; 3],
    /// How much the veins of the wood show.
    grain: f32,
}

const fn surface(bare: [f32; 3], burnt: [f32; 3], grain: f32) -> Surface {
    Surface { bare, burnt, grain }
}

impl Surface {
    pub fn of(material: Option<&str>) -> Self {
        match material.unwrap_or_default() {
            "basswood" => surface([238.0, 217.0, 181.0], [70.0, 38.0, 18.0], 0.4),
            "bamboo" => surface([226.0, 193.0, 140.0], [58.0, 32.0, 16.0], 0.8),
            "mdf" => surface([190.0, 155.0, 115.0], [48.0, 30.0, 20.0], 0.1),
            "cardboard" => surface([200.0, 165.0, 122.0], [66.0, 42.0, 26.0], 0.15),
            "leather" => surface([205.0, 160.0, 115.0], [52.0, 28.0, 16.0], 0.1),
            // These two turn paler.
            "slate" => surface([62.0, 66.0, 72.0], [188.0, 192.0, 196.0], 0.15),
            "black_acrylic" => surface([26.0, 26.0, 29.0], [176.0, 176.0, 180.0], 0.0),
            "stainless" => surface([192.0, 196.0, 200.0], [48.0, 46.0, 50.0], 0.05),
            _ => surface([226.0, 196.0, 150.0], [62.0, 33.0, 15.0], 1.0),
        }
    }

    /// The laser makes this material paler.
    pub fn lightens(material: Option<&str>) -> bool {
        matches!(material, Some("slate" | "black_acrylic"))
    }

    /// Colour at a place in millimetres. `heat` goes from 0, bare, to 1.
    pub fn color(&self, x: f32, y: f32, heat: f32) -> Color32 {
        // Long uneven lines along X, like the veins of a sheet.
        let sway = (x * 0.021).sin() * 2.2 + (x * 0.0057 + 1.3).sin() * 5.0;
        let v = y + sway;
        let vein = (v * 0.55).sin() * 0.5 + (v * 1.7 + 0.6).sin() * 0.3 + (v * 4.3).sin() * 0.2;
        let shade = 1.0 + vein * 0.045 * self.grain;
        let heat = heat.clamp(0.0, 1.0);
        let part = |i: usize| {
            let bare = self.bare[i] * shade;
            (bare + (self.burnt[i] - bare) * heat).clamp(0.0, 255.0) as u8
        };
        Color32::from_rgb(part(0), part(1), part(2))
    }
}

/// Picture of the dots once burnt, at most `side` pixels wide or high. A dot
/// burns a little of the material around it.
pub fn burn(dots: &Dots, surface: Surface, strength: f32, side: usize) -> ColorImage {
    const SPREAD: f32 = 0.16;
    let (w, h) = (dots.columns, dots.rows);
    let heat = |x: usize, y: usize| 1.0 - f32::from(dots.gray[y * w + x]) / 255.0;
    let step = w.max(h).div_ceil(side.max(1)).max(1);
    let size = [w.div_ceil(step), h.div_ceil(step)];
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for top in (0..h).step_by(step) {
        for left in (0..w).step_by(step) {
            let (mut sum, mut count) = (0.0, 0.0);
            for y in top..(top + step).min(h) {
                for x in left..(left + step).min(w) {
                    let own = heat(x, y);
                    let beside = heat(x.saturating_sub(1), y)
                        + heat((x + 1).min(w - 1), y)
                        + heat(x, y.saturating_sub(1))
                        + heat(x, (y + 1).min(h - 1));
                    sum += (own + beside * SPREAD).min(1.0);
                    count += 1.0;
                }
            }
            let mm = dots.step_mm as f32;
            let place = ((left as f32) * mm, (top as f32) * mm);
            pixels.push(surface.color(place.0, place.1, sum / count * strength));
        }
    }
    ColorImage::new(size, pixels)
}
