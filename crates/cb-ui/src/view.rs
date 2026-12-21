//! Bed millimetres (Y up) to screen points (Y down), and back.

use cb_core::kurbo::{Point, Rect as BedRect};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

const MIN_SCALE: f64 = 0.02;
const MAX_SCALE: f64 = 2000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Screen area of the drawing.
    pub area: Rect,
    /// Bed point shown in the middle of the area.
    pub center: Point,
    /// Screen points per millimetre.
    pub scale: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            area: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            center: Point::new(150.0, 100.0),
            scale: 2.0,
        }
    }
}

impl View {
    pub fn to_screen(self, p: Point) -> Pos2 {
        let middle = self.area.center();
        pos2(
            middle.x + ((p.x - self.center.x) * self.scale) as f32,
            middle.y - ((p.y - self.center.y) * self.scale) as f32,
        )
    }

    pub fn to_bed(self, p: Pos2) -> Point {
        let d = p - self.area.center();
        Point::new(
            self.center.x + f64::from(d.x) / self.scale,
            self.center.y - f64::from(d.y) / self.scale,
        )
    }

    pub fn rect_to_screen(&self, r: BedRect) -> Rect {
        Rect::from_two_pos(
            self.to_screen(Point::new(r.x0, r.y0)),
            self.to_screen(Point::new(r.x1, r.y1)),
        )
    }

    /// Bed area currently visible.
    pub fn visible(&self) -> BedRect {
        BedRect::from_points(self.to_bed(self.area.min), self.to_bed(self.area.max))
    }

    /// Length in millimetres of a distance on screen.
    pub fn mm(&self, points: f32) -> f64 {
        f64::from(points) / self.scale
    }

    pub fn pan(&mut self, delta: Vec2) {
        self.center.x -= f64::from(delta.x) / self.scale;
        self.center.y += f64::from(delta.y) / self.scale;
    }

    /// Zooms and keeps the point under the cursor in place.
    pub fn zoom_at(&mut self, cursor: Pos2, factor: f64) {
        let before = self.to_bed(cursor);
        self.scale = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let after = self.to_bed(cursor);
        self.center += before - after;
    }

    pub fn fit(&mut self, r: BedRect) {
        let size = |v: f64| v.max(1.0) * 1.08;
        let x = f64::from(self.area.width()).max(50.0) / size(r.width());
        let y = f64::from(self.area.height()).max(50.0) / size(r.height());
        self.scale = x.min(y).clamp(MIN_SCALE, MAX_SCALE);
        self.center = r.center();
    }

    /// 100 % shows a millimetre at its real size on a 96 dpi screen.
    pub fn percent(&self) -> f64 {
        self.scale / (96.0 / 25.4) * 100.0
    }
}

/// Spacing of ruler marks that keeps them readable: 1, 2 or 5 times a power of
/// ten, at least `min_gap` in the given unit.
pub fn nice_step(min_gap: f64) -> f64 {
    let base = 10f64.powf(min_gap.max(1e-6).log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * base)
        .find(|s| *s >= min_gap * 0.999)
        .unwrap_or(base * 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn y_points_up_on_the_bed_and_down_on_screen() {
        let view = View::default();
        let low = view.to_screen(Point::new(0.0, 0.0));
        let high = view.to_screen(Point::new(0.0, 100.0));
        assert!(high.y < low.y);
        let p = Point::new(12.5, 77.0);
        assert!(view.to_bed(view.to_screen(p)).distance(p) < 1e-3);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let mut view = View::default();
        let cursor = pos2(123.0, 456.0);
        let before = view.to_bed(cursor);
        for factor in [1.3, 1.3, 0.2, 5.0] {
            view.zoom_at(cursor, factor);
            assert!(view.to_bed(cursor).distance(before) < 1e-6);
        }
        view.zoom_at(cursor, 1e30);
        assert_eq!(view.scale, MAX_SCALE);
    }

    #[test]
    fn fit_shows_everything() {
        let mut view = View::default();
        let bed = BedRect::new(0.0, 0.0, 600.0, 600.0);
        view.fit(bed);
        assert!(view.area.contains_rect(view.rect_to_screen(bed)));
    }

    #[test]
    fn steps_are_round() {
        assert_eq!(nice_step(7.0), 10.0);
        assert_eq!(nice_step(1.4), 2.0);
        assert_eq!(nice_step(0.3), 0.5);
    }
}
