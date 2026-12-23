//! Small drawings that explain a setting.

use crate::theme;
use eframe::egui::{
    Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    Kerf,
    Overcut,
    LeadIn,
    Dashes,
    Tabs,
    Interval,
    Angle,
    Cross,
    BothWays,
    ScanOffset,
    Overscan,
    ZStep,
    Outline,
    InnerFirst,
    ShortPath,
}

const HEIGHT: f32 = 120.0;

fn burn(alpha: f32) -> Color32 {
    theme::RED.gamma_multiply(alpha)
}

struct Page<'a> {
    painter: &'a Painter,
    center: Pos2,
}

impl Page<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.center + vec2(x, y)
    }

    fn line(&self, points: &[(f32, f32)], stroke: Stroke) {
        let points = points.iter().map(|p| self.at(p.0, p.1)).collect();
        self.painter.add(Shape::line(points, stroke));
    }

    fn frame(&self, w: f32, h: f32, stroke: Stroke) {
        let r = Rect::from_center_size(self.center, vec2(w, h));
        self.painter.rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
    }

    fn part(&self, w: f32, h: f32) {
        let r = Rect::from_center_size(self.center, vec2(w, h));
        self.painter.rect_filled(r, 0.0, theme::RAISED);
    }

    fn dashed(&self, points: &[(f32, f32)], stroke: Stroke) {
        let points: Vec<Pos2> = points.iter().map(|p| self.at(p.0, p.1)).collect();
        self.painter
            .extend(Shape::dashed_line(&points, stroke, 5.0, 4.0));
    }

    fn dot(&self, x: f32, y: f32) {
        self.painter
            .circle_filled(self.at(x, y), 4.0, theme::CYAN_BRIGHT);
    }

    fn arrow(&self, from: (f32, f32), to: (f32, f32), color: Color32) {
        let (a, b) = (self.at(from.0, from.1), self.at(to.0, to.1));
        let stroke = Stroke::new(1.5, color);
        self.painter.line_segment([a, b], stroke);
        let along = (b - a).normalized() * 5.0;
        for side in [along.rot90(), -along.rot90()] {
            self.painter
                .line_segment([b, b - along + side * 0.7], stroke);
        }
    }

    /// Sweeps inside a box, `shift` moving every other one.
    fn sweeps(&self, gap: f32, shift: f32, stroke: Stroke) {
        let mut y = -34.0;
        let mut back = false;
        while y <= 34.0 {
            let x = if back { shift } else { 0.0 };
            self.line(&[(-70.0 + x, y), (70.0 + x, y)], stroke);
            y += gap;
            back = !back;
        }
    }
}

pub fn show(ui: &mut Ui, art: Art) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme::FIELD);
    let p = Page {
        painter: &painter,
        center: rect.center(),
    };
    let ink = Stroke::new(1.5, theme::TEXT);
    let hot = Stroke::new(2.5, theme::RED);
    let thin = Stroke::new(1.5, burn(0.9));
    let square = [
        (-60.0, 32.0),
        (60.0, 32.0),
        (60.0, -32.0),
        (-60.0, -32.0),
        (-60.0, 32.0),
    ];
    match art {
        Art::Kerf => {
            p.part(150.0, 66.0);
            p.frame(158.0, 74.0, Stroke::new(8.0, burn(0.5)));
            p.dashed(
                &[
                    (-75.0, 33.0),
                    (75.0, 33.0),
                    (75.0, -33.0),
                    (-75.0, -33.0),
                    (-75.0, 33.0),
                ],
                ink,
            );
        }
        Art::Overcut => {
            p.line(&square, hot);
            p.line(&[(-60.0, 38.0), (-25.0, 38.0)], hot);
            p.arrow((-60.0, 44.0), (-25.0, 44.0), theme::CYAN_BRIGHT);
            p.dot(-60.0, 32.0);
        }
        Art::LeadIn => {
            p.part(120.0, 64.0);
            p.line(&square, hot);
            p.line(&[(-84.0, 50.0), (-60.0, 32.0)], hot);
            p.dot(-84.0, 50.0);
        }
        Art::Dashes => {
            for i in 0..6 {
                let x = -100.0 + i as f32 * 35.0;
                p.line(&[(x, 0.0), (x + 24.0, 0.0)], Stroke::new(3.5, theme::RED));
            }
        }
        Art::Tabs => {
            p.part(120.0, 64.0);
            let gap = 9.0;
            for y in [-32.0, 32.0] {
                p.line(&[(-60.0, y), (-gap, y)], hot);
                p.line(&[(gap, y), (60.0, y)], hot);
            }
            p.line(&[(-60.0, -32.0), (-60.0, 32.0)], hot);
            p.line(&[(60.0, -32.0), (60.0, 32.0)], hot);
        }
        Art::Interval => {
            p.sweeps(11.0, 0.0, hot);
            p.arrow((86.0, -34.0), (86.0, -23.0), theme::CYAN_BRIGHT);
            p.arrow((86.0, -23.0), (86.0, -34.0), theme::CYAN_BRIGHT);
        }
        Art::Angle => {
            for i in 0..9 {
                let x = -66.0 + i as f32 * 14.0;
                p.line(&[(x, 34.0), (x + 34.0, -34.0)], thin);
            }
        }
        Art::Cross => {
            p.sweeps(11.0, 0.0, thin);
            for i in 0..13 {
                let x = -66.0 + i as f32 * 11.0;
                p.line(&[(x, 36.0), (x, -36.0)], thin);
            }
        }
        Art::BothWays => {
            for (i, y) in [-30.0, -10.0, 10.0, 30.0].into_iter().enumerate() {
                let (a, b) = if i % 2 == 0 {
                    (-70.0, 70.0)
                } else {
                    (70.0, -70.0)
                };
                p.arrow((a, y), (b, y), theme::RED);
            }
        }
        Art::ScanOffset => {
            p.sweeps(8.0, 9.0, hot);
            p.arrow((-70.0, 47.0), (-61.0, 47.0), theme::CYAN_BRIGHT);
        }
        Art::Overscan => {
            for y in [-24.0, -8.0, 8.0, 24.0] {
                p.line(&[(-60.0, y), (60.0, y)], hot);
                p.dashed(&[(-95.0, y), (-60.0, y)], ink);
                p.dashed(&[(60.0, y), (95.0, y)], ink);
            }
        }
        Art::ZStep => {
            p.painter.rect_filled(
                Rect::from_min_max(p.at(-90.0, -10.0), p.at(90.0, 44.0)),
                0.0,
                theme::RAISED,
            );
            for (i, depth) in [6.0, 22.0, 40.0].into_iter().enumerate() {
                let x = -55.0 + i as f32 * 55.0;
                p.line(&[(x, -45.0), (x, depth)], hot);
                p.dot(x, depth);
            }
        }
        Art::Outline => {
            p.sweeps(8.0, 0.0, thin);
            p.frame(144.0, 74.0, Stroke::new(3.0, theme::CYAN_BRIGHT));
        }
        Art::InnerFirst => {
            p.frame(140.0, 76.0, ink);
            p.painter
                .circle_stroke(p.at(-25.0, 0.0), 18.0, Stroke::new(2.5, theme::RED));
            for (x, y, n) in [(-25.0, 0.0, "1"), (48.0, 20.0, "2")] {
                let font = eframe::egui::FontId::proportional(15.0);
                let middle = eframe::egui::Align2::CENTER_CENTER;
                p.painter.text(p.at(x, y), middle, n, font, theme::TEXT);
            }
        }
        Art::ShortPath => {
            let spots = [
                (-80.0, 20.0),
                (-40.0, -22.0),
                (5.0, 14.0),
                (45.0, -20.0),
                (82.0, 18.0),
            ];
            for pair in spots.windows(2) {
                p.dashed(pair, ink);
            }
            for (x, y) in spots {
                let r = Rect::from_center_size(p.at(x, y), vec2(18.0, 18.0));
                p.painter.rect_filled(r, 2.0, theme::RED);
            }
        }
    }
}

/// Page with the bed, Y up, that gives the way from the bed to the screen.
pub fn bed_page(
    ui: &mut Ui,
    height: f32,
    bed: (f64, f64),
) -> (Painter, impl Fn([f64; 2]) -> Pos2 + use<>) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 3.0, theme::OFF_BED);
    let inner = area.shrink(10.0);
    let scale = (f64::from(inner.width()) / bed.0).min(f64::from(inner.height()) / bed.1);
    let size = vec2((bed.0 * scale) as f32, (bed.1 * scale) as f32);
    let sheet = Rect::from_center_size(inner.center(), size);
    painter.rect_filled(sheet, 0.0, Color32::WHITE);
    let place = move |p: [f64; 2]| {
        pos2(
            sheet.left() + (p[0] * scale) as f32,
            sheet.bottom() - (p[1] * scale) as f32,
        )
    };
    (painter, place)
}
