//! Pictures drawn with lines: thick in the shadows, thin in the light.

use cb_core::kurbo::Point;
use cb_core::{DitherMode, ImageData};
use std::f64::consts::TAU;

/// Paler than this stays bare, or the background would be full of dashes.
const PALEST: f64 = 0.04;
/// Bare material left between two lines, so that they are still seen.
const MOST: f64 = 0.94;
/// From this shade, a second set of lines crosses the first one.
const CROSS: f64 = 0.35;

/// Lines of one picture, in millimetres from its middle.
pub(crate) struct Screen {
    mode: DitherMode,
    pitch: f64,
    /// Direction of the lines: cosine and sine.
    turn: (f64, f64),
    dot: f64,
}

impl Screen {
    pub fn new(image: &ImageData, dot_mm: f64) -> Self {
        let (sin, cos) = image.line_angle_deg.to_radians().sin_cos();
        Self {
            mode: image.dither,
            // Thinner lines would melt together.
            pitch: image.line_mm.max(3.0 * dot_mm),
            turn: (cos, sin),
            dot: dot_mm,
        }
    }

    /// Part of a dot covered by a line that covers `shade` of the area.
    fn cover(&self, across: f64, shade: f64) -> f64 {
        let half = shade * self.pitch / 2.0;
        let far = (across - (across / self.pitch).round() * self.pitch).abs();
        let side = self.dot / 2.0;
        (((far + side).min(half) - (far - side).max(-half)) / self.dot).clamp(0.0, 1.0)
    }

    /// Part of the dot at `p` to burn. `shade` goes from 0, bare, to 1.
    fn at(&self, p: Point, shade: f64) -> f64 {
        if shade < PALEST {
            return 0.0;
        }
        let shade = shade.min(MOST);
        let along = p.x * self.turn.0 + p.y * self.turn.1;
        let across = p.y * self.turn.0 - p.x * self.turn.1;
        match self.mode {
            DitherMode::Waves => {
                let sway = (along / (9.0 * self.pitch) * TAU).sin() * 0.9 * self.pitch;
                self.cover(across + sway, shade)
            }
            DitherMode::Spiral => {
                let turn = p.y.atan2(p.x) / TAU;
                self.cover(p.to_vec2().hypot() - turn * self.pitch, shade)
            }
            DitherMode::Hatching => {
                let first = if shade < CROSS {
                    shade
                } else {
                    CROSS + (shade - CROSS) * 0.5
                };
                // Both together cover as much as the shade asks.
                let second = 1.0 - (1.0 - shade) / (1.0 - first);
                self.cover(across, first).max(self.cover(along, second))
            }
            _ => self.cover(across, shade),
        }
    }

    /// One value per dot: 0 burns, 255 does not. `place` tells where a dot is.
    pub fn draw(
        &self,
        gray: &[u8],
        columns: usize,
        place: impl Fn(usize, usize) -> Point,
    ) -> Vec<u8> {
        gray.iter()
            .enumerate()
            .map(|(i, gray)| {
                let (column, row) = (i % columns, i / columns);
                let part = self.at(place(column, row), 1.0 - f64::from(*gray) / 255.0);
                // Dots half covered are burnt by turns, evenly spread.
                let turn = (column as f64 * 0.754_877_666 + row as f64 * 0.569_840_291).fract();
                if part > 0.15 && part > 0.1 + 0.8 * turn {
                    0
                } else {
                    255
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burnt(mode: DitherMode, gray: u8, angle: f64) -> f64 {
        let mut image = ImageData::new(10, 10, 4.0, vec![gray; 100]).unwrap();
        image.dither = mode;
        image.line_angle_deg = angle;
        let screen = Screen::new(&image, 0.1);
        let place = |x: usize, y: usize| Point::new(x as f64 * 0.1 - 20.0, 20.0 - y as f64 * 0.1);
        let dots = screen.draw(&vec![gray; 160_000], 400, place);
        dots.iter().filter(|d| **d == 0).count() as f64 / 160_000.0
    }

    #[test]
    fn lines_burn_as_much_as_the_picture_is_dark() {
        for mode in DitherMode::ALL.into_iter().filter(|m| m.has_lines()) {
            for angle in [0.0, 30.0, 90.0] {
                for gray in [230, 180, 128, 60] {
                    let wanted = 1.0 - f64::from(gray) / 255.0;
                    let found = burnt(mode, gray, angle);
                    let close = (found - wanted).abs() < 0.07;
                    assert!(close, "{mode:?} {gray} {angle}: {found} for {wanted}");
                }
                assert_eq!(burnt(mode, 255, angle), 0.0);
                assert!(burnt(mode, 0, angle) > 0.85);
            }
        }
    }

    #[test]
    fn strange_settings_do_not_panic() {
        let mut image = ImageData::new(1, 1, 1.0, vec![0]).unwrap();
        for (line, angle) in [(0.0, 0.0), (1e9, 1e9), (0.8, -720.0)] {
            image.dither = DitherMode::Spiral;
            (image.line_mm, image.line_angle_deg) = (line, angle);
            let screen = Screen::new(&image, 0.1);
            assert_eq!(screen.draw(&[0], 1, |_, _| Point::ZERO).len(), 1);
        }
    }
}
