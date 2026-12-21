//! Shapes on the bed. Each kind is drawn around its own origin and placed with
//! an affine transform.

use crate::geom::{self, FillRule, Polyline, Region};
use crate::image::ImageData;
use crate::layer::LayerId;
use crate::text::{TextError, TextShape};
use kurbo::{Affine, BezPath, Ellipse, Point, Rect, RoundedRect, Shape as _, Vec2};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

/// Curves approximated by kurbo stay this close to the exact shape.
const CURVE_ACCURACY: f64 = 1e-3;
/// Deepest nesting of groups accepted from a file or a command.
const MAX_GROUP_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ShapeError {
    #[error("{0} must be a positive number")]
    NotPositive(&'static str),
    #[error("a polygon needs 3 to 1000 sides, not {0}")]
    Sides(u32),
    #[error("the transform is not valid or flattens the shape")]
    Transform,
    #[error("the path is empty or holds invalid numbers")]
    Path,
    #[error("a group needs at least one shape")]
    EmptyGroup,
    #[error("groups are nested too deeply")]
    TooDeep,
    #[error(transparent)]
    Text(#[from] TextError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ShapeId(pub u64);

impl fmt::Display for ShapeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Stores a path as SVG path data.
pub(crate) mod svg_path {
    use kurbo::BezPath;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(path: &BezPath, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&path.to_svg())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BezPath, D::Error> {
        let text = String::deserialize(d)?;
        BezPath::from_svg(&text).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShapeKind {
    /// Centered on the origin.
    Rect {
        width: f64,
        height: f64,
        #[serde(default)]
        corner_radius: f64,
    },
    Ellipse {
        rx: f64,
        ry: f64,
    },
    Polygon {
        sides: u32,
        radius: f64,
        /// Turns the polygon into a star: inner radius over outer radius.
        #[serde(default)]
        star_ratio: Option<f64>,
    },
    Path {
        #[serde(rename = "d", with = "svg_path")]
        path: BezPath,
    },
    Text(TextShape),
    Image(ImageData),
    Group {
        children: Vec<Arc<Shape>>,
    },
}

fn positive(name: &'static str, v: f64) -> Result<(), ShapeError> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        Err(ShapeError::NotPositive(name))
    }
}

impl ShapeKind {
    pub fn validate(&self) -> Result<(), ShapeError> {
        self.validate_at(0)
    }

    fn validate_at(&self, depth: usize) -> Result<(), ShapeError> {
        match self {
            Self::Rect {
                width,
                height,
                corner_radius,
            } => {
                positive("width", *width)?;
                positive("height", *height)?;
                if !(corner_radius.is_finite() && *corner_radius >= 0.0) {
                    return Err(ShapeError::NotPositive("corner_radius"));
                }
            }
            Self::Ellipse { rx, ry } => {
                positive("rx", *rx)?;
                positive("ry", *ry)?;
            }
            Self::Polygon {
                sides,
                radius,
                star_ratio,
            } => {
                if !(3..=1000).contains(sides) {
                    return Err(ShapeError::Sides(*sides));
                }
                positive("radius", *radius)?;
                if let Some(ratio) = star_ratio {
                    positive("star_ratio", *ratio)?;
                }
            }
            Self::Path { path } => {
                if path.elements().len() < 2 || !geom::is_finite_path(path) {
                    return Err(ShapeError::Path);
                }
            }
            Self::Text(text) => {
                text.spec.validate()?;
                if !geom::is_finite_path(&text.outline) {
                    return Err(ShapeError::Path);
                }
            }
            Self::Image(image) => {
                positive("width_mm", image.width_mm)?;
                positive("height_mm", image.height_mm)?;
            }
            Self::Group { children } => {
                if children.is_empty() {
                    return Err(ShapeError::EmptyGroup);
                }
                if depth >= MAX_GROUP_DEPTH {
                    return Err(ShapeError::TooDeep);
                }
                for child in children {
                    check_transform(child.transform)?;
                    child.kind.validate_at(depth + 1)?;
                }
            }
        }
        Ok(())
    }

    /// Outline around the shape's own origin. Pictures give their frame.
    pub fn local_path(&self) -> BezPath {
        match self {
            Self::Rect {
                width,
                height,
                corner_radius,
            } => {
                let rect = Rect::from_center_size(Point::ZERO, (*width, *height));
                let radius = corner_radius.min(width.min(*height) / 2.0);
                if radius > 0.0 {
                    RoundedRect::from_rect(rect, radius).to_path(CURVE_ACCURACY)
                } else {
                    rect.to_path(CURVE_ACCURACY)
                }
            }
            Self::Ellipse { rx, ry } => {
                Ellipse::new(Point::ZERO, (*rx, *ry), 0.0).to_path(CURVE_ACCURACY)
            }
            Self::Polygon {
                sides,
                radius,
                star_ratio,
            } => polygon_path(*sides, *radius, *star_ratio),
            Self::Path { path } => path.clone(),
            Self::Text(text) => text.outline.clone(),
            Self::Image(image) => {
                Rect::from_center_size(Point::ZERO, (image.width_mm, image.height_mm))
                    .to_path(CURVE_ACCURACY)
            }
            Self::Group { children } => {
                let mut path = BezPath::new();
                for child in children {
                    path.extend(child.to_bezpath().iter());
                }
                path
            }
        }
    }
}

fn polygon_path(sides: u32, radius: f64, star_ratio: Option<f64>) -> BezPath {
    let count = if star_ratio.is_some() {
        sides * 2
    } else {
        sides
    };
    let points = (0..count)
        .map(|i| {
            let angle = std::f64::consts::FRAC_PI_2
                + std::f64::consts::TAU * f64::from(i) / f64::from(count);
            let r = match star_ratio {
                Some(ratio) if i % 2 == 1 => radius * ratio,
                _ => radius,
            };
            Point::new(r * angle.cos(), r * angle.sin())
        })
        .collect();
    Polyline::closed(points).to_bezpath()
}

fn check_transform(m: [f64; 6]) -> Result<(), ShapeError> {
    let affine = Affine::new(m);
    if affine.is_finite() && affine.determinant().abs() > 1e-12 {
        Ok(())
    } else {
        Err(ShapeError::Transform)
    }
}

/// A shape before the project gives it an identifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewShape {
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_layer")]
    pub layer: LayerId,
    /// Coefficients `[a, b, c, d, e, f]` as in [`kurbo::Affine`].
    #[serde(default = "identity")]
    pub transform: [f64; 6],
    pub kind: ShapeKind,
}

fn default_layer() -> LayerId {
    LayerId::DEFAULT
}

fn identity() -> [f64; 6] {
    Affine::IDENTITY.as_coeffs()
}

impl NewShape {
    pub fn new(layer: LayerId, kind: ShapeKind) -> Self {
        Self {
            name: String::new(),
            layer,
            transform: identity(),
            kind,
        }
    }

    pub fn at(mut self, x: f64, y: f64) -> Self {
        self.transform = Affine::translate((x, y)).as_coeffs();
        self
    }

    /// Rectangle given by its lower left corner.
    pub fn rect(layer: LayerId, x: f64, y: f64, width: f64, height: f64) -> Self {
        let kind = ShapeKind::Rect {
            width,
            height,
            corner_radius: 0.0,
        };
        Self::new(layer, kind).at(x + width / 2.0, y + height / 2.0)
    }

    pub fn path(layer: LayerId, path: BezPath) -> Self {
        Self::new(layer, ShapeKind::Path { path })
    }

    pub fn validate(&self) -> Result<(), ShapeError> {
        check_transform(self.transform)?;
        self.kind.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub id: ShapeId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub layer: LayerId,
    pub transform: [f64; 6],
    pub kind: ShapeKind,
    /// Places left uncut, in the shape's own coordinates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<[f64; 2]>,
}

/// One drawable part of a shape, with groups resolved.
#[derive(Debug, Clone, Copy)]
pub struct Leaf<'a> {
    pub shape: &'a Shape,
    /// From the part's own coordinates to the bed.
    pub affine: Affine,
}

impl Leaf<'_> {
    pub fn path(&self) -> BezPath {
        self.affine * self.shape.kind.local_path()
    }

    pub fn fill_rule(&self) -> FillRule {
        // Letters may overlap, and fonts rely on the winding direction.
        match self.shape.kind {
            ShapeKind::Text(_) => FillRule::NonZero,
            _ => FillRule::EvenOdd,
        }
    }

    pub fn tab_points(&self) -> impl Iterator<Item = Point> + '_ {
        self.shape
            .tabs
            .iter()
            .map(|t| self.affine * Point::new(t[0], t[1]))
    }
}

impl Shape {
    pub fn affine(&self) -> Affine {
        Affine::new(self.transform)
    }

    pub fn set_affine(&mut self, affine: Affine) {
        self.transform = affine.as_coeffs();
    }

    /// Outline on the bed.
    pub fn to_bezpath(&self) -> BezPath {
        self.affine() * self.kind.local_path()
    }

    pub fn bounding_box(&self) -> Rect {
        let path = self.to_bezpath();
        if path.elements().is_empty() {
            let anchor = self.affine() * Point::ZERO;
            return Rect::from_points(anchor, anchor);
        }
        path.bounding_box()
    }

    pub fn translate(&mut self, delta: Vec2) {
        self.set_affine(Affine::translate(delta) * self.affine());
    }

    pub fn scale_around(&mut self, center: Point, sx: f64, sy: f64) {
        self.set_affine(scale_around(center, sx, sy) * self.affine());
    }

    pub fn rotate_around(&mut self, center: Point, angle_rad: f64) {
        self.set_affine(Affine::rotate_about(angle_rad, center) * self.affine());
    }

    pub fn leaves(&self) -> Vec<Leaf<'_>> {
        fn walk<'a>(shape: &'a Shape, parent: Affine, out: &mut Vec<Leaf<'a>>) {
            let affine = parent * shape.affine();
            match &shape.kind {
                ShapeKind::Group { children } => {
                    for child in children {
                        walk(child, affine, out);
                    }
                }
                _ => out.push(Leaf { shape, affine }),
            }
        }
        let mut out = Vec::new();
        walk(self, Affine::IDENTITY, &mut out);
        out
    }

    /// Area covered by the closed outlines.
    pub fn region(&self) -> Region {
        self.leaves()
            .iter()
            .filter(|l| !matches!(l.shape.kind, ShapeKind::Image(_)))
            .map(|l| {
                let lines = geom::flatten(&l.path(), geom::DEFAULT_TOLERANCE_MM);
                Region::from_polylines(&lines, l.fill_rule())
            })
            .fold(Region::default(), |a, b| {
                a.combine(&b, geom::RegionOp::Union)
            })
    }

    pub fn validate(&self) -> Result<(), ShapeError> {
        check_transform(self.transform)?;
        self.kind.validate()
    }

    pub fn set_layer(&mut self, layer: LayerId) {
        self.layer = layer;
        if let ShapeKind::Group { children } = &mut self.kind {
            for child in children {
                Arc::make_mut(child).set_layer(layer);
            }
        }
    }
}

pub fn scale_around(center: Point, sx: f64, sy: f64) -> Affine {
    Affine::translate(center.to_vec2())
        * Affine::scale_non_uniform(sx, sy)
        * Affine::translate(-center.to_vec2())
}

/// Smallest box around all the shapes.
pub fn bounds_of<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Option<Rect> {
    shapes
        .into_iter()
        .map(Shape::bounding_box)
        .filter(|r| r.is_finite())
        .reduce(|a, b| a.union(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(kind: ShapeKind) -> Shape {
        Shape {
            id: ShapeId(1),
            name: String::new(),
            layer: LayerId::DEFAULT,
            transform: identity(),
            kind,
            tabs: vec![],
        }
    }

    fn samples() -> Vec<Shape> {
        let rect = ShapeKind::Rect {
            width: 20.0,
            height: 10.0,
            corner_radius: 2.0,
        };
        let star = ShapeKind::Polygon {
            sides: 5,
            radius: 8.0,
            star_ratio: Some(0.5),
        };
        let group = ShapeKind::Group {
            children: vec![Arc::new(shape(rect.clone()))],
        };
        vec![
            shape(rect),
            shape(ShapeKind::Ellipse { rx: 7.0, ry: 3.0 }),
            shape(star),
            shape(group),
        ]
    }

    #[test]
    fn rigid_moves_keep_length_and_area() {
        for mut s in samples() {
            let measure = |s: &Shape| {
                let lines = geom::flatten(&s.to_bezpath(), 1e-3);
                (
                    lines.iter().map(Polyline::length).sum::<f64>(),
                    lines.iter().map(|l| l.signed_area().abs()).sum::<f64>(),
                )
            };
            let before = measure(&s);
            s.rotate_around(Point::new(3.0, -4.0), 0.7);
            s.translate(Vec2::new(100.0, 50.0));
            let after = measure(&s);
            assert!((before.0 - after.0).abs() < 0.02 && (before.1 - after.1).abs() < 0.05);
            s.scale_around(Point::ZERO, 2.0, 2.0);
            assert!((measure(&s).1 / before.1 - 4.0).abs() < 0.01);
        }
    }

    #[test]
    fn full_turn_comes_back() {
        for mut s in samples() {
            let before = s.bounding_box();
            for _ in 0..360 {
                s.rotate_around(before.center(), 1f64.to_radians());
            }
            let after = s.bounding_box();
            assert!((before.x0 - after.x0).abs() < 1e-6 && (before.y1 - after.y1).abs() < 1e-6);
        }
    }

    #[test]
    fn invalid_shapes_are_rejected() {
        let bad = [
            ShapeKind::Rect {
                width: 0.0,
                height: 1.0,
                corner_radius: 0.0,
            },
            ShapeKind::Ellipse {
                rx: f64::NAN,
                ry: 1.0,
            },
            ShapeKind::Polygon {
                sides: 2,
                radius: 1.0,
                star_ratio: None,
            },
            ShapeKind::Path {
                path: BezPath::new(),
            },
            ShapeKind::Group { children: vec![] },
        ];
        for kind in bad {
            assert!(kind.validate().is_err(), "{kind:?}");
        }
        let mut flat = NewShape::rect(LayerId::DEFAULT, 0.0, 0.0, 1.0, 1.0);
        flat.transform = [0.0; 6];
        assert_eq!(flat.validate(), Err(ShapeError::Transform));
    }

    #[test]
    fn shapes_survive_json() {
        for s in samples() {
            let json = serde_json::to_string(&s).unwrap();
            assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), s);
        }
    }
}
