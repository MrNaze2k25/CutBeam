//! Objects ready to make: give the text, get the drawing.

use crate::geom::Polyline;
use crate::text::{AlignX, AlignY, FontBook, TextError, TextShape, TextSpec};
use crate::{LayerId, NewShape, ShapeKind};
use kurbo::{Affine, BezPath, Point, Shape as _};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    Sign,
    KeyRing,
    Coaster,
    GiftTag,
    Medal,
    Bookmark,
    HouseNumber,
    PetTag,
}

impl Model {
    pub const ALL: [Self; 8] = [
        Self::Sign,
        Self::KeyRing,
        Self::Coaster,
        Self::GiftTag,
        Self::Medal,
        Self::Bookmark,
        Self::HouseNumber,
        Self::PetTag,
    ];

    /// Usual width and height in millimetres.
    pub fn size(self) -> (f64, f64) {
        match self {
            Self::Sign => (180.0, 80.0),
            Self::KeyRing => (60.0, 25.0),
            Self::Coaster => (95.0, 95.0),
            Self::GiftTag => (75.0, 38.0),
            Self::Medal => (60.0, 60.0),
            Self::Bookmark => (140.0, 28.0),
            Self::HouseNumber => (120.0, 120.0),
            Self::PetTag => (32.0, 32.0),
        }
    }

    /// Round models have a single size.
    pub fn is_round(self) -> bool {
        matches!(self, Self::Coaster | Self::Medal | Self::PetTag)
    }

    /// Some have no room for a second line.
    pub fn has_second_line(self) -> bool {
        !matches!(self, Self::KeyRing | Self::Bookmark)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TemplateOptions {
    pub model: Model,
    pub width_mm: f64,
    pub height_mm: f64,
    pub first: String,
    pub second: String,
    pub font_family: String,
    pub bold: bool,
    pub hole_mm: f64,
    /// Line engraved along the edge.
    pub border: bool,
    pub cut: LayerId,
    pub engrave: LayerId,
}

impl TemplateOptions {
    pub fn new(model: Model, cut: LayerId, engrave: LayerId) -> Self {
        let (width_mm, height_mm) = model.size();
        Self {
            model,
            width_mm,
            height_mm,
            first: String::new(),
            second: String::new(),
            font_family: TextSpec::default().font_family,
            bold: true,
            hole_mm: if model == Model::Sign { 5.0 } else { 4.0 },
            border: !matches!(model, Model::KeyRing | Model::PetTag),
            cut,
            engrave,
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TemplateError {
    #[error("the object is too small")]
    TooSmall,
    #[error("{0} is not a valid value")]
    BadValue(&'static str),
    #[error(transparent)]
    Text(#[from] TextError),
}

struct Maker<'a> {
    o: &'a TemplateOptions,
    shapes: Vec<NewShape>,
}

impl Maker<'_> {
    fn add(&mut self, layer: LayerId, kind: ShapeKind, x: f64, y: f64) {
        self.shapes.push(NewShape::new(layer, kind).at(x, y));
    }

    fn circle(&mut self, layer: LayerId, x: f64, y: f64, radius: f64) {
        let kind = ShapeKind::Ellipse {
            rx: radius,
            ry: radius,
        };
        self.add(layer, kind, x, y);
    }

    fn rect(&mut self, layer: LayerId, width: f64, height: f64, corner_radius: f64) {
        let kind = ShapeKind::Rect {
            width,
            height,
            corner_radius,
        };
        self.add(layer, kind, 0.0, 0.0);
    }

    /// Text in the middle of a box, as large as the box allows. The inside of
    /// each letter is engraved.
    fn text(
        &mut self,
        text: &str,
        at: Point,
        room: (f64, f64),
        bend_deg: f64,
    ) -> Result<(), TextError> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        let mut spec = TextSpec {
            text: text.to_owned(),
            font_family: self.o.font_family.clone(),
            height_mm: 10.0,
            bold: self.o.bold,
            align_x: AlignX::Center,
            align_y: AlignY::Middle,
            bend_deg,
            ..TextSpec::default()
        };
        let book = FontBook::system();
        let bounds = book.outline(&spec, text)?.bounding_box();
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return Ok(());
        }
        let scale = (room.0 / bounds.width()).min(room.1 / bounds.height());
        spec.height_mm = (10.0 * scale).clamp(0.5, 1000.0);
        let bounds = book.outline(&spec, text)?.bounding_box();
        // Letters without a tail would look too high otherwise.
        let shift = at - bounds.center();
        let kind = ShapeKind::Text(TextShape {
            spec,
            outline: BezPath::new(),
        });
        self.add(self.o.engrave, kind, shift.x, shift.y);
        Ok(())
    }
}

/// A star with its tip up.
fn star(radius: f64) -> ShapeKind {
    ShapeKind::Polygon {
        sides: 5,
        radius,
        star_ratio: Some(0.45),
    }
}

/// Shapes of the object, its middle at zero.
pub fn build(o: &TemplateOptions) -> Result<Vec<NewShape>, TemplateError> {
    for (name, v, low, high) in [
        ("width", o.width_mm, 1.0, 5000.0),
        ("height", o.height_mm, 1.0, 5000.0),
        ("hole", o.hole_mm, 0.0, 200.0),
    ] {
        if !(low..=high).contains(&v) {
            return Err(TemplateError::BadValue(name));
        }
    }
    let (w, h) = (
        o.width_mm,
        if o.model.is_round() {
            o.width_mm
        } else {
            o.height_mm
        },
    );
    let hole = o.hole_mm / 2.0;
    // Wood left around a hole.
    let rim = hole + 3.0;
    let (cut, engrave) = (o.cut, o.engrave);
    if w.min(h) < 12.0 || (hole > 0.0 && h.min(w) < 4.0 * hole) {
        return Err(TemplateError::TooSmall);
    }
    let mut m = Maker {
        o,
        shapes: Vec::new(),
    };
    let two = o.model.has_second_line() && !o.second.trim().is_empty();
    match o.model {
        Model::Sign | Model::HouseNumber => {
            let radius = (w.min(h) * 0.12).min(12.0);
            m.rect(cut, w, h, radius);
            if o.border {
                m.rect(engrave_line(o), w - 6.0, h - 6.0, (radius - 3.0).max(0.0));
            }
            let side = if hole > 0.0 && o.model == Model::Sign {
                for x in [-1.0, 1.0] {
                    m.circle(cut, x * (w / 2.0 - rim - 3.0), 0.0, hole);
                }
                2.0 * (rim + hole + 8.0)
            } else {
                14.0
            };
            let room = (w - side, h - 16.0);
            if two {
                m.text(
                    &o.first,
                    Point::new(0.0, h * 0.11),
                    (room.0, room.1 * 0.58),
                    0.0,
                )?;
                m.text(
                    &o.second,
                    Point::new(0.0, -h * 0.25),
                    (room.0 * 0.9, room.1 * 0.26),
                    0.0,
                )?;
            } else {
                m.text(&o.first, Point::ZERO, (room.0, room.1 * 0.8), 0.0)?;
            }
        }
        Model::KeyRing | Model::Bookmark => {
            let radius = if o.model == Model::KeyRing {
                h / 2.0
            } else {
                5.0
            };
            m.rect(cut, w, h, radius.min(h / 2.0));
            if o.border {
                m.rect(engrave_line(o), w - 4.0, h - 4.0, (radius - 2.0).max(0.0));
            }
            let taken = if hole > 0.0 { 2.0 * rim + 1.0 } else { 4.0 };
            if hole > 0.0 {
                m.circle(cut, -w / 2.0 + rim + 1.0, 0.0, hole);
            }
            let end = if o.model == Model::KeyRing {
                h * 0.25
            } else {
                7.0
            };
            let room = (w - taken - end, h * 0.52);
            m.text(&o.first, Point::new((taken - end) / 2.0, 0.0), room, 0.0)?;
        }
        Model::GiftTag => {
            let nick = h * 0.3;
            let (x, y) = (w / 2.0, h / 2.0);
            let points = [
                (-x + nick, -y),
                (x, -y),
                (x, y),
                (-x + nick, y),
                (-x, y - nick),
                (-x, -y + nick),
            ];
            let outline = Polyline::closed(points.map(Point::from).to_vec());
            m.shapes.push(NewShape::path(cut, outline.to_bezpath()));
            if o.border {
                let smaller = Affine::scale_non_uniform((w - 5.0) / w, (h - 5.0) / h);
                let line = smaller * outline.to_bezpath();
                m.shapes.push(NewShape::path(engrave_line(o), line));
            }
            let taken = 2.0 * rim + 2.0;
            m.circle(cut, -x + rim + 2.0, 0.0, hole.max(0.5));
            let middle = (taken - 5.0) / 2.0;
            let room = (w - taken - 9.0, h - 11.0);
            if two {
                m.text(
                    &o.first,
                    Point::new(middle, h * 0.13),
                    (room.0, room.1 * 0.5),
                    0.0,
                )?;
                m.text(
                    &o.second,
                    Point::new(middle, -h * 0.2),
                    (room.0, room.1 * 0.3),
                    0.0,
                )?;
            } else {
                m.text(
                    &o.first,
                    Point::new(middle, 0.0),
                    (room.0, room.1 * 0.75),
                    0.0,
                )?;
            }
        }
        Model::Coaster | Model::PetTag => {
            let radius = w / 2.0;
            m.circle(cut, 0.0, 0.0, radius);
            if o.border {
                m.circle(engrave_line(o), 0.0, 0.0, radius - 4.0);
            }
            let mut top = 0.0;
            if o.model == Model::PetTag {
                m.circle(cut, 0.0, radius - rim, hole.max(0.5));
                top = rim;
            }
            let wide = w * 0.74;
            let middle = -top * 0.55;
            if two {
                m.text(
                    &o.first,
                    Point::new(0.0, middle + w * 0.09),
                    (wide, w * 0.26),
                    0.0,
                )?;
                m.text(
                    &o.second,
                    Point::new(0.0, middle - w * 0.17),
                    (wide * 0.8, w * 0.12),
                    0.0,
                )?;
            } else {
                m.text(&o.first, Point::new(0.0, middle), (wide, w * 0.36), 0.0)?;
            }
        }
        Model::Medal => {
            let radius = w / 2.0;
            m.circle(cut, 0.0, 0.0, radius);
            if hole > 0.0 {
                // A ring of wood holds the ribbon.
                let y = radius - hole - 2.0;
                m.circle(cut, 0.0, y, hole);
            }
            if o.border {
                m.circle(engrave_line(o), 0.0, 0.0, radius - 2.0);
            }
            m.add(engrave, star(w * 0.15), 0.0, 0.0);
            // The first text goes over the star, the second one under it.
            let down = if hole > 0.0 { w * 0.06 } else { 0.0 };
            m.text(
                &o.first,
                Point::new(0.0, w * 0.27 - down),
                (w * 0.7, w * 0.22),
                80.0,
            )?;
            m.text(
                &o.second,
                Point::new(0.0, -w * 0.29),
                (w * 0.62, w * 0.2),
                -80.0,
            )?;
        }
    }
    Ok(m.shapes)
}

/// The border is a thin frame, so it can be filled like the text.
fn engrave_line(o: &TemplateOptions) -> LayerId {
    o.engrave
}

/// Turns the border into a band, which a filled layer can engrave.
pub fn thicken_borders(shapes: Vec<NewShape>, o: &TemplateOptions, width_mm: f64) -> Vec<NewShape> {
    shapes
        .into_iter()
        .map(|s| {
            let line = s.layer == o.engrave
                && matches!(
                    s.kind,
                    ShapeKind::Rect { .. } | ShapeKind::Ellipse { .. } | ShapeKind::Path { .. }
                );
            if !line {
                return s;
            }
            let outer = Affine::new(s.transform) * s.kind.local_path();
            let b = outer.bounding_box();
            let less = |size: f64| ((size - 2.0 * width_mm) / size).max(0.1);
            let center = b.center().to_vec2();
            let smaller = Affine::translate(center)
                * Affine::scale_non_uniform(less(b.width()), less(b.height()))
                * Affine::translate(-center);
            let mut path = outer.clone();
            path.extend((smaller * outer).iter());
            NewShape::path(s.layer, path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::flatten;
    use crate::{Command, CommandRegistry, Project};
    use kurbo::Rect;

    const CUT: LayerId = LayerId::Cut(0);
    const ENGRAVE: LayerId = LayerId::Cut(1);

    fn made(o: &TemplateOptions) -> Project {
        let shapes = thicken_borders(build(o).unwrap(), o, 0.6);
        let mut project = Project::default();
        CommandRegistry::default()
            .execute(&mut project, Command::AddShapes { shapes })
            .unwrap();
        project
    }

    #[test]
    fn every_model_keeps_its_texts_on_the_wood() {
        for model in Model::ALL {
            for (first, second) in [
                ("Ok", ""),
                ("Bienvenue chez nous", "Depuis 2026"),
                ("Été", "été à la plage gy"),
            ] {
                for border in [false, true] {
                    let mut o = TemplateOptions::new(model, CUT, ENGRAVE);
                    (o.first, o.second) = (first.into(), second.into());
                    o.border = border;
                    let project = made(&o);
                    let mut outline: Option<Polyline> = None;
                    let mut holes = Vec::new();
                    let mut texts: Vec<Rect> = Vec::new();
                    for s in project.shapes() {
                        let lines = flatten(&s.to_bezpath(), 0.01);
                        if s.layer == CUT {
                            match outline {
                                None => outline = Some(lines[0].clone()),
                                Some(_) => holes.push(lines[0].clone()),
                            }
                        } else if matches!(s.kind, ShapeKind::Text(_)) {
                            texts.push(s.bounding_box());
                        }
                        let outline = outline.as_ref().unwrap();
                        for p in lines.iter().flat_map(|l| &l.points).step_by(7) {
                            let edge = s.layer == CUT && holes.is_empty();
                            assert!(edge || outline.contains(*p), "{model:?} {first} {p:?}");
                            let on_hole = s.layer == ENGRAVE
                                && holes
                                    .iter()
                                    .any(|h| h.contains(*p) || h.nearest(*p).unwrap().0 < 0.5);
                            assert!(!on_hole, "{model:?} {first}: text on a hole");
                        }
                    }
                    assert!(!texts.is_empty());
                    if let [a, b] = texts[..] {
                        assert!(a.intersect(b).area() <= 0.0, "{model:?}: texts meet");
                    }
                }
            }
        }
    }

    #[test]
    fn small_objects_are_refused() {
        let mut o = TemplateOptions::new(Model::KeyRing, CUT, ENGRAVE);
        o.height_mm = 6.0;
        assert_eq!(build(&o), Err(TemplateError::TooSmall));
        o.height_mm = f64::NAN;
        assert_eq!(build(&o), Err(TemplateError::BadValue("height")));
    }
}
