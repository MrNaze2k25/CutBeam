//! Icons drawn with lines, on a grid of 24 units.

use crate::theme;
use eframe::egui::{
    Color32, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    New,
    Open,
    Save,
    Import,
    Export,
    Cut,
    Copy,
    Paste,
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ZoomPage,
    ZoomSelection,
    Preview,
    Gcode,
    Settings,
    Feedback,
    Server,
    Select,
    Lines,
    Rectangle,
    Ellipse,
    Polygon,
    Nodes,
    Tabs,
    Text,
    Measure,
    MoveLaser,
    Offset,
    Weld,
    Union,
    Difference,
    Intersection,
    GridArray,
    CircularArray,
    QrCode,
    Lock,
    Unlock,
    MirrorH,
    MirrorV,
    AlignLeft,
    AlignCenterX,
    AlignRight,
    AlignTop,
    AlignCenterY,
    AlignBottom,
    DistributeX,
    DistributeY,
    BedCenter,
    Group,
    Ungroup,
    Play,
    Pause,
    Stop,
    Home,
    Frame,
    Up,
    Down,
    Left,
    Right,
    Eye,
    EyeOff,
    Trash,
    Plus,
    Wizard,
    Star,
    Scissors,
    Pencil,
    Wrench,
    Picture,
    Box,
    Nest,
    Brush,
    Hinge,
    Check,
    Price,
    Photo,
    Cutout,
    Tiles,
    Jig,
    Models,
    Series,
}

struct Pen<'a> {
    painter: &'a Painter,
    rect: Rect,
    line: Stroke,
    accent: Stroke,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + vec2(x, y) * (self.rect.width() / 24.0)
    }

    fn scale(&self, v: f32) -> f32 {
        v * self.rect.width() / 24.0
    }

    fn path(&self, points: &[(f32, f32)]) {
        self.path_with(points, self.line);
    }

    fn path_with(&self, points: &[(f32, f32)], stroke: Stroke) {
        let points: Vec<Pos2> = points.iter().map(|p| self.at(p.0, p.1)).collect();
        self.painter.line(points, stroke);
    }

    fn closed(&self, points: &[(f32, f32)], stroke: Stroke) {
        let points: Vec<Pos2> = points.iter().map(|p| self.at(p.0, p.1)).collect();
        self.painter.add(Shape::closed_line(points, stroke));
    }

    fn solid(&self, points: &[(f32, f32)], color: Color32) {
        let points: Vec<Pos2> = points.iter().map(|p| self.at(p.0, p.1)).collect();
        self.painter
            .add(Shape::convex_polygon(points, color, Stroke::NONE));
    }

    fn rect_with(&self, x: f32, y: f32, w: f32, h: f32, stroke: Stroke) {
        let r = Rect::from_min_max(self.at(x, y), self.at(x + w, y + h));
        self.painter
            .rect_stroke(r, self.scale(1.5), stroke, StrokeKind::Middle);
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) {
        self.rect_with(x, y, w, h, self.line);
    }

    fn block(&self, x: f32, y: f32, w: f32, h: f32, color: Color32) {
        let r = Rect::from_min_max(self.at(x, y), self.at(x + w, y + h));
        self.painter.rect_filled(r, self.scale(0.8), color);
    }

    fn circle_with(&self, x: f32, y: f32, r: f32, stroke: Stroke) {
        self.painter
            .circle_stroke(self.at(x, y), self.scale(r), stroke);
    }

    fn circle(&self, x: f32, y: f32, r: f32) {
        self.circle_with(x, y, r, self.line);
    }

    fn dot(&self, x: f32, y: f32, r: f32, color: Color32) {
        self.painter
            .circle_filled(self.at(x, y), self.scale(r), color);
    }

    /// Angles in degrees, clockwise from the right.
    fn arc(&self, x: f32, y: f32, r: f32, from: f32, to: f32, stroke: Stroke) {
        let points: Vec<(f32, f32)> = (0..=16)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 16.0).to_radians();
                (x + r * a.cos(), y + r * a.sin())
            })
            .collect();
        self.path_with(&points, stroke);
    }
}

pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32, accent: Color32) {
    let width = (rect.width() / 24.0 * 1.7).max(1.2);
    let p = Pen {
        painter,
        rect,
        line: Stroke::new(width, color),
        accent: Stroke::new(width, accent),
    };
    let (ink, hot) = (p.line, p.accent);
    match icon {
        Icon::New => {
            p.path(&[(14.0, 3.0), (6.0, 3.0), (6.0, 21.0), (12.0, 21.0)]);
            p.path(&[(14.0, 3.0), (18.0, 7.0), (18.0, 12.0)]);
            p.path_with(&[(18.0, 14.0), (18.0, 22.0)], hot);
            p.path_with(&[(14.0, 18.0), (22.0, 18.0)], hot);
        }
        Icon::Open => {
            p.path(&[
                (3.0, 19.0),
                (3.0, 5.0),
                (9.0, 5.0),
                (11.0, 8.0),
                (19.0, 8.0),
                (19.0, 11.0),
            ]);
            p.closed(&[(3.0, 19.0), (7.0, 11.0), (22.0, 11.0), (18.0, 19.0)], hot);
        }
        Icon::Save => {
            p.closed(
                &[
                    (4.0, 4.0),
                    (17.0, 4.0),
                    (20.0, 7.0),
                    (20.0, 20.0),
                    (4.0, 20.0),
                ],
                ink,
            );
            p.path(&[(8.0, 4.0), (8.0, 9.0), (15.0, 9.0), (15.0, 4.0)]);
            p.rect_with(8.0, 13.0, 8.0, 7.0, hot);
        }
        Icon::Import | Icon::Export => {
            p.path(&[(4.0, 14.0), (4.0, 20.0), (20.0, 20.0), (20.0, 14.0)]);
            p.path_with(&[(12.0, 3.0), (12.0, 15.0)], hot);
            if icon == Icon::Import {
                p.path_with(&[(7.5, 10.5), (12.0, 15.0), (16.5, 10.5)], hot);
            } else {
                p.path_with(&[(7.5, 7.5), (12.0, 3.0), (16.5, 7.5)], hot);
            }
        }
        Icon::Cut => {
            p.path(&[(7.0, 3.0), (15.5, 16.0)]);
            p.path(&[(17.0, 3.0), (8.5, 16.0)]);
            p.circle_with(6.5, 18.5, 2.8, hot);
            p.circle_with(17.5, 18.5, 2.8, hot);
        }
        Icon::Copy => {
            p.path(&[
                (15.0, 5.0),
                (15.0, 3.0),
                (4.0, 3.0),
                (4.0, 16.0),
                (7.0, 16.0),
            ]);
            p.rect_with(9.0, 8.0, 11.0, 13.0, hot);
        }
        Icon::Paste => {
            p.path(&[
                (9.0, 5.0),
                (5.0, 5.0),
                (5.0, 21.0),
                (19.0, 21.0),
                (19.0, 5.0),
                (15.0, 5.0),
            ]);
            p.rect_with(9.0, 3.0, 6.0, 4.0, hot);
            p.path_with(&[(8.5, 12.0), (15.5, 12.0)], hot);
            p.path_with(&[(8.5, 16.0), (13.0, 16.0)], hot);
        }
        Icon::Undo => {
            p.path_with(&[(8.0, 4.0), (3.5, 8.5), (8.0, 13.0)], hot);
            p.path(&[(3.5, 8.5), (14.0, 8.5)]);
            p.arc(14.0, 14.0, 5.5, -90.0, 90.0, ink);
            p.path(&[(14.0, 19.5), (8.0, 19.5)]);
        }
        Icon::Redo => {
            p.path_with(&[(16.0, 4.0), (20.5, 8.5), (16.0, 13.0)], hot);
            p.path(&[(20.5, 8.5), (10.0, 8.5)]);
            p.arc(10.0, 14.0, 5.5, -90.0, -270.0, ink);
            p.path(&[(10.0, 19.5), (16.0, 19.5)]);
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            p.circle(10.0, 10.0, 6.5);
            p.path(&[(15.0, 15.0), (21.0, 21.0)]);
            p.path_with(&[(7.0, 10.0), (13.0, 10.0)], hot);
            if icon == Icon::ZoomIn {
                p.path_with(&[(10.0, 7.0), (10.0, 13.0)], hot);
            }
        }
        Icon::ZoomPage | Icon::ZoomSelection => {
            for (x, y, dx, dy) in [
                (3.0, 3.0, 5.0, 5.0),
                (21.0, 3.0, -5.0, 5.0),
                (3.0, 21.0, 5.0, -5.0),
                (21.0, 21.0, -5.0, -5.0),
            ] {
                p.path(&[(x + dx, y), (x, y), (x, y + dy)]);
            }
            if icon == Icon::ZoomPage {
                p.rect_with(7.5, 7.0, 9.0, 10.0, hot);
            } else {
                p.block(8.5, 8.5, 7.0, 7.0, hot.color);
            }
        }
        Icon::Preview => {
            p.rect(3.0, 4.0, 18.0, 13.0);
            p.path(&[(8.0, 21.0), (16.0, 21.0)]);
            p.solid(&[(10.0, 7.0), (15.5, 10.5), (10.0, 14.0)], hot.color);
        }
        Icon::Gcode => {
            p.path(&[
                (14.0, 3.0),
                (5.0, 3.0),
                (5.0, 21.0),
                (19.0, 21.0),
                (19.0, 8.0),
            ]);
            p.path(&[(14.0, 3.0), (19.0, 8.0)]);
            p.path_with(
                &[(8.0, 17.0), (11.0, 12.0), (13.0, 15.5), (16.0, 11.0)],
                hot,
            );
        }
        Icon::Settings => {
            for (y, x) in [(6.0, 15.0), (12.0, 8.0), (18.0, 13.0)] {
                p.path(&[(3.0, y), (x - 2.5, y)]);
                p.path(&[(x + 2.5, y), (21.0, y)]);
                p.circle_with(x, y, 2.5, hot);
            }
        }
        Icon::Feedback => {
            p.closed(
                &[
                    (3.0, 4.0),
                    (21.0, 4.0),
                    (21.0, 16.0),
                    (11.0, 16.0),
                    (6.5, 20.5),
                    (6.5, 16.0),
                    (3.0, 16.0),
                ],
                ink,
            );
            for x in [8.0, 12.0, 16.0] {
                p.dot(x, 10.0, 1.4, hot.color);
            }
        }
        Icon::Server => {
            p.rect(3.0, 4.0, 18.0, 6.5);
            p.rect(3.0, 13.5, 18.0, 6.5);
            p.dot(7.0, 7.2, 1.4, hot.color);
            p.dot(7.0, 16.8, 1.4, hot.color);
        }
        Icon::Select => {
            p.closed(
                &[
                    (6.0, 3.0),
                    (6.0, 18.0),
                    (10.0, 14.5),
                    (12.5, 20.5),
                    (15.0, 19.3),
                    (12.5, 13.5),
                    (18.0, 13.0),
                ],
                ink,
            );
        }
        Icon::Lines => {
            p.path(&[(4.0, 19.0), (9.0, 7.0), (14.0, 15.0), (20.0, 5.0)]);
            for (x, y) in [(4.0, 19.0), (9.0, 7.0), (14.0, 15.0), (20.0, 5.0)] {
                p.dot(x, y, 1.9, hot.color);
            }
        }
        Icon::Rectangle => p.rect(4.0, 6.0, 16.0, 12.0),
        Icon::Ellipse => {
            let points: Vec<(f32, f32)> = (0..32)
                .map(|i| {
                    let a = i as f32 / 32.0 * std::f32::consts::TAU;
                    (12.0 + 9.0 * a.cos(), 12.0 + 6.5 * a.sin())
                })
                .collect();
            p.closed(&points, ink);
        }
        Icon::Polygon => {
            let points: Vec<(f32, f32)> = (0..6)
                .map(|i| {
                    let a = i as f32 / 6.0 * std::f32::consts::TAU;
                    (12.0 + 9.0 * a.cos(), 12.0 + 9.0 * a.sin())
                })
                .collect();
            p.closed(&points, ink);
        }
        Icon::Nodes => {
            p.arc(12.0, 19.0, 11.0, -160.0, -20.0, ink);
            p.path_with(&[(4.0, 5.0), (20.0, 5.0)], hot);
            p.block(10.0, 6.0, 4.0, 4.0, ink.color);
            p.dot(4.0, 5.0, 2.0, hot.color);
            p.dot(20.0, 5.0, 2.0, hot.color);
        }
        Icon::Tabs => {
            p.path(&[(9.0, 5.0), (4.0, 5.0), (4.0, 19.0), (9.0, 19.0)]);
            p.path(&[(15.0, 5.0), (20.0, 5.0), (20.0, 19.0), (15.0, 19.0)]);
            p.path_with(&[(12.0, 2.0), (12.0, 8.0)], hot);
            p.path_with(&[(12.0, 16.0), (12.0, 22.0)], hot);
        }
        Icon::Text => {
            p.path(&[(5.0, 8.0), (5.0, 4.0), (19.0, 4.0), (19.0, 8.0)]);
            p.path(&[(12.0, 4.0), (12.0, 20.0)]);
            p.path_with(&[(8.0, 20.0), (16.0, 20.0)], hot);
        }
        Icon::Measure => {
            p.closed(&[(2.5, 16.0), (16.0, 2.5), (21.5, 8.0), (8.0, 21.5)], ink);
            for i in 0..4 {
                let d = i as f32 * 3.0;
                p.path_with(&[(6.0 + d, 12.5 - d), (8.2 + d, 14.7 - d)], hot);
            }
        }
        Icon::MoveLaser => {
            p.circle(12.0, 12.0, 6.0);
            for (a, b) in [
                ((12.0, 2.0), (12.0, 8.0)),
                ((12.0, 16.0), (12.0, 22.0)),
                ((2.0, 12.0), (8.0, 12.0)),
                ((16.0, 12.0), (22.0, 12.0)),
            ] {
                p.path(&[a, b]);
            }
            p.dot(12.0, 12.0, 2.0, hot.color);
        }
        Icon::Offset => {
            p.rect_with(2.5, 4.0, 19.0, 16.0, hot);
            p.rect(7.0, 8.5, 10.0, 7.0);
        }
        Icon::Weld => {
            p.arc(9.0, 12.0, 6.0, 53.0, 307.0, ink);
            p.arc(16.0, 12.0, 5.8, -125.0, 125.0, ink);
            p.dot(12.6, 7.2, 1.7, hot.color);
            p.dot(12.6, 16.8, 1.7, hot.color);
        }
        Icon::Union => {
            p.closed(
                &[
                    (3.0, 3.0),
                    (15.0, 3.0),
                    (15.0, 9.0),
                    (21.0, 9.0),
                    (21.0, 21.0),
                    (9.0, 21.0),
                    (9.0, 15.0),
                    (3.0, 15.0),
                ],
                hot,
            );
        }
        Icon::Difference => {
            p.closed(
                &[
                    (3.0, 3.0),
                    (15.0, 3.0),
                    (15.0, 9.0),
                    (9.0, 9.0),
                    (9.0, 15.0),
                    (3.0, 15.0),
                ],
                hot,
            );
            p.path(&[(18.0, 9.0), (21.0, 9.0), (21.0, 12.0)]);
            p.path(&[(21.0, 18.0), (21.0, 21.0), (18.0, 21.0)]);
            p.path(&[(12.0, 21.0), (9.0, 21.0), (9.0, 18.0)]);
        }
        Icon::Intersection => {
            p.rect(3.0, 3.0, 12.0, 12.0);
            p.rect(9.0, 9.0, 12.0, 12.0);
            p.block(9.8, 9.8, 4.6, 4.6, hot.color);
        }
        Icon::GridArray => {
            for i in 0..3 {
                for j in 0..3 {
                    let (x, y) = (3.0 + i as f32 * 7.0, 3.0 + j as f32 * 7.0);
                    let stroke = if i + j == 0 { hot } else { ink };
                    p.rect_with(x, y, 4.0, 4.0, stroke);
                }
            }
        }
        Icon::CircularArray => {
            for i in 0..8 {
                let a = (i as f32 * 45.0 - 90.0).to_radians();
                let color = if i == 0 { hot.color } else { ink.color };
                p.dot(12.0 + 8.5 * a.cos(), 12.0 + 8.5 * a.sin(), 2.1, color);
            }
        }
        Icon::QrCode => {
            for (x, y) in [(3.0, 3.0), (14.0, 3.0), (3.0, 14.0)] {
                p.rect(x, y, 7.0, 7.0);
                p.block(x + 2.5, y + 2.5, 2.0, 2.0, ink.color);
            }
            for (x, y) in [
                (14.0, 14.0),
                (18.5, 14.0),
                (16.2, 16.6),
                (14.0, 19.0),
                (18.5, 19.0),
            ] {
                p.block(x, y, 2.4, 2.4, hot.color);
            }
        }
        Icon::Lock | Icon::Unlock => {
            p.rect(5.0, 11.0, 14.0, 9.0);
            let lift = if icon == Icon::Lock { 0.0 } else { -2.5 };
            p.arc(12.0, 8.5 + lift, 4.0, -180.0, 0.0, ink);
            p.path(&[(8.0, 8.5 + lift), (8.0, 11.0)]);
            if icon == Icon::Lock {
                p.path(&[(16.0, 8.5), (16.0, 11.0)]);
            }
            p.dot(12.0, 15.5, 1.6, hot.color);
        }
        Icon::MirrorH | Icon::MirrorV => {
            let flip = |x: f32, y: f32| {
                if icon == Icon::MirrorH {
                    (x, y)
                } else {
                    (y, x)
                }
            };
            p.path_with(&[flip(12.0, 2.0), flip(12.0, 22.0)], hot);
            p.closed(&[flip(9.0, 6.0), flip(9.0, 18.0), flip(2.5, 18.0)], ink);
            p.closed(&[flip(15.0, 6.0), flip(15.0, 18.0), flip(21.5, 18.0)], ink);
        }
        Icon::AlignLeft | Icon::AlignCenterX | Icon::AlignRight => {
            let (axis, a, b) = match icon {
                Icon::AlignLeft => (3.0, 5.5, 5.5),
                Icon::AlignCenterX => (12.0, 4.0, 7.5),
                _ => (21.0, 2.5, 9.5),
            };
            p.rect(a, 5.0, 16.0, 5.0);
            p.rect(b, 14.0, 9.0, 5.0);
            p.path_with(&[(axis, 2.0), (axis, 22.0)], hot);
        }
        Icon::AlignTop | Icon::AlignCenterY | Icon::AlignBottom => {
            let (axis, a, b) = match icon {
                Icon::AlignTop => (3.0, 5.5, 5.5),
                Icon::AlignCenterY => (12.0, 4.0, 7.5),
                _ => (21.0, 2.5, 9.5),
            };
            p.rect(5.0, a, 5.0, 16.0);
            p.rect(14.0, b, 5.0, 9.0);
            p.path_with(&[(2.0, axis), (22.0, axis)], hot);
        }
        Icon::DistributeX => {
            p.path_with(&[(3.0, 3.0), (3.0, 21.0)], hot);
            p.path_with(&[(21.0, 3.0), (21.0, 21.0)], hot);
            p.rect(9.0, 6.0, 6.0, 12.0);
        }
        Icon::DistributeY => {
            p.path_with(&[(3.0, 3.0), (21.0, 3.0)], hot);
            p.path_with(&[(3.0, 21.0), (21.0, 21.0)], hot);
            p.rect(6.0, 9.0, 12.0, 6.0);
        }
        Icon::BedCenter => {
            p.rect(3.0, 4.0, 18.0, 16.0);
            p.path_with(&[(12.0, 8.0), (12.0, 16.0)], hot);
            p.path_with(&[(8.0, 12.0), (16.0, 12.0)], hot);
        }
        Icon::Group | Icon::Ungroup => {
            p.rect(6.0, 6.0, 7.0, 6.0);
            p.rect(11.0, 12.0, 7.0, 6.0);
            if icon == Icon::Group {
                p.rect_with(2.5, 2.5, 19.0, 19.0, hot);
            } else {
                for (x, y) in [(2.5, 2.5), (21.5, 2.5), (2.5, 21.5), (21.5, 21.5)] {
                    p.dot(x, y, 1.8, hot.color);
                }
            }
        }
        Icon::Play => p.solid(&[(7.0, 4.0), (20.0, 12.0), (7.0, 20.0)], hot.color),
        Icon::Pause => {
            p.block(6.0, 4.0, 4.0, 16.0, ink.color);
            p.block(14.0, 4.0, 4.0, 16.0, ink.color);
        }
        Icon::Stop => p.block(5.0, 5.0, 14.0, 14.0, ink.color),
        Icon::Home => {
            p.path(&[(3.0, 11.5), (12.0, 3.5), (21.0, 11.5)]);
            p.path(&[(6.0, 9.5), (6.0, 20.0), (18.0, 20.0), (18.0, 9.5)]);
            p.dot(12.0, 14.5, 2.2, hot.color);
        }
        Icon::Frame => {
            p.rect_with(4.0, 5.0, 16.0, 14.0, ink);
            for (x, y) in [(4.0, 5.0), (20.0, 5.0), (20.0, 19.0), (4.0, 19.0)] {
                p.dot(x, y, 2.0, hot.color);
            }
        }
        Icon::Up => p.path(&[(5.0, 15.5), (12.0, 8.0), (19.0, 15.5)]),
        Icon::Down => p.path(&[(5.0, 8.5), (12.0, 16.0), (19.0, 8.5)]),
        Icon::Left => p.path(&[(15.5, 5.0), (8.0, 12.0), (15.5, 19.0)]),
        Icon::Right => p.path(&[(8.5, 5.0), (16.0, 12.0), (8.5, 19.0)]),
        Icon::Eye | Icon::EyeOff => {
            p.arc(12.0, 18.0, 11.0, -148.0, -32.0, ink);
            p.arc(12.0, 6.0, 11.0, 32.0, 148.0, ink);
            if icon == Icon::Eye {
                p.dot(12.0, 12.0, 3.0, hot.color);
            } else {
                p.path(&[(4.0, 20.0), (20.0, 4.0)]);
            }
        }
        Icon::Trash => {
            p.path(&[(4.0, 6.0), (20.0, 6.0)]);
            p.path(&[(9.0, 6.0), (9.0, 3.5), (15.0, 3.5), (15.0, 6.0)]);
            p.path(&[(6.0, 6.0), (7.0, 20.5), (17.0, 20.5), (18.0, 6.0)]);
        }
        Icon::Plus => {
            p.path_with(&[(12.0, 5.0), (12.0, 19.0)], hot);
            p.path_with(&[(5.0, 12.0), (19.0, 12.0)], hot);
        }
        Icon::Scissors => {
            p.circle_with(6.0, 6.5, 3.0, hot);
            p.circle_with(6.0, 17.5, 3.0, hot);
            p.path(&[(8.6, 8.2), (21.0, 17.5)]);
            p.path(&[(8.6, 15.8), (21.0, 6.5)]);
        }
        Icon::Pencil => {
            p.closed(
                &[
                    (4.0, 20.0),
                    (5.0, 15.0),
                    (16.0, 4.0),
                    (20.0, 8.0),
                    (9.0, 19.0),
                ],
                ink,
            );
            p.path_with(&[(13.0, 7.0), (17.0, 11.0)], hot);
        }
        Icon::Wrench => {
            p.circle(12.0, 12.0, 7.0);
            p.circle_with(12.0, 12.0, 2.5, hot);
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                let at = |r: f32| (12.0 + r * a.cos(), 12.0 + r * a.sin());
                p.path(&[at(7.0), at(10.5)]);
            }
        }
        Icon::Picture => {
            p.rect(3.0, 5.0, 18.0, 14.0);
            p.path_with(
                &[
                    (5.0, 16.0),
                    (10.0, 11.0),
                    (13.0, 14.0),
                    (16.0, 11.0),
                    (19.0, 14.0),
                ],
                hot,
            );
        }
        Icon::Box => {
            p.closed(
                &[
                    (12.0, 3.0),
                    (20.0, 7.5),
                    (20.0, 16.5),
                    (12.0, 21.0),
                    (4.0, 16.5),
                    (4.0, 7.5),
                ],
                ink,
            );
            p.path_with(&[(4.0, 7.5), (12.0, 12.0), (20.0, 7.5)], hot);
            p.path_with(&[(12.0, 12.0), (12.0, 21.0)], hot);
        }
        Icon::Nest => {
            p.rect(3.0, 3.0, 9.0, 11.0);
            p.rect_with(15.0, 3.0, 6.0, 6.0, hot);
            p.rect_with(3.0, 17.0, 9.0, 4.0, hot);
            p.rect(15.0, 12.0, 6.0, 9.0);
        }
        Icon::Brush => {
            p.path(&[(20.0, 3.0), (11.0, 12.0)]);
            p.path(&[(21.0, 4.0), (13.0, 14.0)]);
            p.closed(
                &[
                    (9.0, 12.0),
                    (13.0, 15.0),
                    (11.0, 19.0),
                    (4.0, 20.0),
                    (6.5, 14.0),
                ],
                hot,
            );
        }
        Icon::Hinge => {
            p.path(&[(3.0, 21.0), (3.0, 12.0)]);
            p.arc(12.0, 12.0, 9.0, 180.0, 270.0, ink);
            p.path(&[(12.0, 3.0), (21.0, 3.0)]);
            for angle in [188.0_f32, 208.0, 228.0, 248.0, 268.0] {
                let (s, c) = angle.to_radians().sin_cos();
                let at = |r: f32| (12.0 + r * c, 12.0 + r * s);
                p.path_with(&[at(3.5), at(6.5)], hot);
            }
        }
        Icon::Check => {
            p.rect(4.0, 4.0, 16.0, 17.0);
            p.path(&[(9.0, 4.0), (9.0, 2.0), (15.0, 2.0), (15.0, 4.0)]);
            p.path_with(&[(8.0, 13.0), (11.0, 16.0), (16.5, 9.5)], hot);
        }
        Icon::Price => {
            p.closed(
                &[
                    (3.0, 3.0),
                    (12.0, 3.0),
                    (21.0, 12.0),
                    (12.0, 21.0),
                    (3.0, 12.0),
                ],
                ink,
            );
            p.circle_with(8.0, 8.0, 1.8, hot);
        }
        Icon::Photo => {
            p.rect(3.0, 6.0, 18.0, 14.0);
            p.path(&[(8.0, 6.0), (9.5, 3.5), (14.5, 3.5), (16.0, 6.0)]);
            p.circle_with(12.0, 13.0, 4.0, hot);
        }
        Icon::Cutout => {
            p.path_with(&[(4.0, 20.0), (4.0, 18.0)], ink);
            for (a, b) in [
                ((3.0, 3.0), (7.0, 3.0)),
                ((17.0, 3.0), (21.0, 3.0)),
                ((3.0, 3.0), (3.0, 7.0)),
                ((21.0, 3.0), (21.0, 7.0)),
                ((3.0, 11.0), (3.0, 14.0)),
                ((21.0, 11.0), (21.0, 14.0)),
                ((10.5, 3.0), (13.5, 3.0)),
            ] {
                p.path(&[a, b]);
            }
            p.circle_with(12.0, 10.0, 3.6, hot);
            p.path_with(
                &[
                    (5.0, 21.0),
                    (6.5, 17.0),
                    (12.0, 15.5),
                    (17.5, 17.0),
                    (19.0, 21.0),
                ],
                hot,
            );
        }
        Icon::Tiles => {
            p.rect(3.0, 5.0, 18.0, 14.0);
            for x in [9.0, 15.0] {
                for y in [5.0, 10.0, 15.0] {
                    p.path_with(&[(x, y), (x, y + 3.5)], hot);
                }
            }
        }
        Icon::Jig => {
            p.rect(3.0, 3.0, 18.0, 18.0);
            for (x, y) in [(8.0, 8.0), (16.0, 8.0), (8.0, 16.0), (16.0, 16.0)] {
                p.circle_with(x, y, 2.6, hot);
            }
        }
        Icon::Models => {
            p.rect(3.0, 6.0, 18.0, 12.0);
            p.circle(6.5, 12.0, 1.2);
            p.path_with(&[(11.0, 9.5), (17.0, 9.5)], hot);
            p.path_with(&[(14.0, 9.5), (14.0, 15.0)], hot);
        }
        Icon::Series => {
            p.rect(3.0, 3.0, 8.0, 8.0);
            p.rect_with(13.0, 3.0, 8.0, 8.0, hot);
            p.rect_with(3.0, 13.0, 8.0, 8.0, hot);
            p.rect(13.0, 13.0, 8.0, 8.0);
        }
        Icon::Star => {
            let points: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let r = if i % 2 == 0 { 10.0 } else { 4.2 };
                    let a = (i as f32 * 36.0 - 90.0).to_radians();
                    (12.0 + r * a.cos(), 12.5 + r * a.sin())
                })
                .collect();
            // Filled with triangles: a star is not convex.
            for i in 0..5 {
                let (a, b) = (points[(i * 2 + 9) % 10], points[i * 2 + 1]);
                p.solid(&[a, points[i * 2], b, (12.0, 12.5)], accent);
            }
            p.closed(&points, ink);
        }
        Icon::Wizard => {
            p.path(&[(4.0, 20.0), (14.0, 10.0)]);
            for (x, y) in [(17.0, 3.0), (20.5, 11.0), (9.5, 4.5)] {
                p.path_with(&[(x, y - 2.0), (x, y + 2.0)], hot);
                p.path_with(&[(x - 2.0, y), (x + 2.0, y)], hot);
            }
        }
    }
}

/// Icon in a flat button. `label` is the tooltip and the name for screen
/// readers.
pub struct IconButton<'a> {
    pub icon: Icon,
    pub label: &'a str,
    pub size: f32,
    pub active: bool,
    pub enabled: bool,
}

impl<'a> IconButton<'a> {
    pub fn new(icon: Icon, label: &'a str) -> Self {
        Self {
            icon,
            label,
            size: 26.0,
            active: false,
            enabled: true,
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let enabled = self.enabled && ui.is_enabled();
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(self.size), sense);
        response
            .widget_info(|| WidgetInfo::selected(Role::Button, enabled, self.active, self.label));
        if ui.is_rect_visible(rect) {
            let pressed = enabled && response.is_pointer_button_down_on();
            let fill = if self.active || pressed {
                theme::CYAN
            } else if enabled && response.hovered() {
                theme::HOVER
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, theme::ROUNDING, fill);
            if response.has_focus() {
                ui.painter().rect_stroke(
                    rect,
                    theme::ROUNDING,
                    Stroke::new(1.0, theme::CYAN_BRIGHT),
                    StrokeKind::Inside,
                );
            }
            let (ink, accent) = match (enabled, fill == theme::CYAN) {
                (false, _) => (theme::DISABLED, theme::DISABLED),
                (true, true) => (Color32::WHITE, Color32::WHITE),
                (true, false) => (theme::TEXT, theme::CYAN_BRIGHT),
            };
            let area = rect.shrink(self.size * 0.17);
            paint(ui.painter(), area, self.icon, ink, accent);
        }
        response.on_hover_text(self.label)
    }
}
