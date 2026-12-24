//! Text settings and their conversion to outlines.

use crate::geom::{FillRule, Region, flatten, polylines_to_bezpath};
use kurbo::{Affine, BezPath, Point, Shape as _};
use serde::{Deserialize, Serialize};
use skrifa::attribute::Style;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};
use std::sync::OnceLock;

const MAX_CHARS: usize = 5000;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TextError {
    #[error("no usable font found on this computer")]
    NoFont,
    #[error("the font '{0}' could not be read")]
    BadFont(String),
    #[error("text setting {0} is out of range")]
    BadSetting(&'static str),
    #[error("the text is longer than {MAX_CHARS} characters")]
    TooLong,
    #[error("the text is empty")]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AlignX {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AlignY {
    Top,
    Middle,
    /// The first line sits on the anchor.
    #[default]
    Baseline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextSpec {
    /// May hold tokens such as `{serial}` or `{csv:1}`.
    pub text: String,
    pub font_family: String,
    /// Height of a capital letter.
    pub height_mm: f64,
    pub bold: bool,
    pub italic: bool,
    pub uppercase: bool,
    /// Merge overlapping letters into one outline.
    pub welded: bool,
    pub letter_spacing_mm: f64,
    pub line_spacing_mm: f64,
    pub align_x: AlignX,
    pub align_y: AlignY,
    /// Angle of the arc the text follows. Zero keeps it straight.
    pub bend_deg: f64,
    /// Moves the text away from its anchor, or from the arc when bent.
    pub baseline_offset_mm: f64,
}

impl Default for TextSpec {
    fn default() -> Self {
        Self {
            text: String::new(),
            font_family: "Arial".into(),
            height_mm: 10.0,
            bold: false,
            italic: false,
            uppercase: false,
            welded: false,
            letter_spacing_mm: 0.0,
            line_spacing_mm: 0.0,
            align_x: AlignX::Left,
            align_y: AlignY::Baseline,
            bend_deg: 0.0,
            baseline_offset_mm: 0.0,
        }
    }
}

impl TextSpec {
    pub fn validate(&self) -> Result<(), TextError> {
        let checks = [
            ("height_mm", self.height_mm, 0.1, 2000.0),
            ("letter_spacing_mm", self.letter_spacing_mm, -500.0, 500.0),
            ("line_spacing_mm", self.line_spacing_mm, -500.0, 500.0),
            ("bend_deg", self.bend_deg, -360.0, 360.0),
            (
                "baseline_offset_mm",
                self.baseline_offset_mm,
                -2000.0,
                2000.0,
            ),
        ];
        for (name, value, min, max) in checks {
            if !(min..=max).contains(&value) {
                return Err(TextError::BadSetting(name));
            }
        }
        if self.text.trim().is_empty() {
            return Err(TextError::Empty);
        }
        if self.text.chars().count() > MAX_CHARS {
            return Err(TextError::TooLong);
        }
        Ok(())
    }

    pub fn has_variables(&self) -> bool {
        self.text.contains('{')
    }
}

/// Text with its outline, so a project looks the same without the font.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextShape {
    pub spec: TextSpec,
    #[serde(with = "crate::shape::svg_path", default)]
    pub outline: BezPath,
}

/// Fonts installed on this computer.
pub struct FontBook {
    db: fontdb::Database,
    families: Vec<String>,
}

impl FontBook {
    /// Scans the system fonts on first use.
    pub fn system() -> &'static FontBook {
        static BOOK: OnceLock<FontBook> = OnceLock::new();
        BOOK.get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            Self::from_database(db)
        })
    }

    pub fn from_database(db: fontdb::Database) -> Self {
        let mut families: Vec<String> = db
            .faces()
            .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
            .filter(|name| !name.starts_with('@') && !name.starts_with('.'))
            .collect();
        families.sort_unstable();
        families.dedup();
        Self { db, families }
    }

    pub fn families(&self) -> &[String] {
        &self.families
    }

    fn find(&self, spec: &TextSpec) -> Option<fontdb::ID> {
        let families = [
            fontdb::Family::Name(&spec.font_family),
            fontdb::Family::SansSerif,
            // Common stand-ins where Arial is not installed.
            fontdb::Family::Name("Liberation Sans"),
            fontdb::Family::Name("DejaVu Sans"),
        ];
        let query = fontdb::Query {
            families: &families,
            weight: if spec.bold {
                fontdb::Weight::BOLD
            } else {
                fontdb::Weight::NORMAL
            },
            stretch: fontdb::Stretch::Normal,
            style: if spec.italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
        };
        self.db
            .query(&query)
            .or_else(|| self.db.faces().next().map(|f| f.id))
    }

    /// Outline of `text`, which is `spec.text` once its tokens are replaced.
    pub fn outline(&self, spec: &TextSpec, text: &str) -> Result<BezPath, TextError> {
        spec.validate()?;
        let id = self.find(spec).ok_or(TextError::NoFont)?;
        let bad_font = || TextError::BadFont(spec.font_family.clone());
        self.db
            .with_face_data(id, |data, index| {
                FontRef::from_index(data, index)
                    .map(|font| layout(&font, spec, text))
                    .map_err(|_| bad_font())
            })
            .ok_or_else(bad_font)?
    }
}

struct Pen {
    path: BezPath,
    place: Affine,
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.place * pt(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.place * pt(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path
            .quad_to(self.place * pt(x1, y1), self.place * pt(x, y));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.path.curve_to(
            self.place * pt(x1, y1),
            self.place * pt(x2, y2),
            self.place * pt(x, y),
        );
    }
    fn close(&mut self) {
        self.path.close_path();
    }
}

fn pt(x: f32, y: f32) -> Point {
    Point::new(f64::from(x), f64::from(y))
}

/// Height of the drawn "H", since some fonts declare a wrong one.
fn capital_height(font: &FontRef<'_>) -> Option<f64> {
    let outline = font.outline_glyphs().get(font.charmap().map('H')?)?;
    let mut pen = Pen {
        path: BezPath::new(),
        place: Affine::IDENTITY,
    };
    let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
    outline.draw(settings, &mut pen).ok()?;
    let height = pen.path.bounding_box().height();
    (height.is_finite() && height > 0.0).then_some(height)
}

fn layout(font: &FontRef<'_>, spec: &TextSpec, text: &str) -> BezPath {
    let place = LocationRef::default();
    let metrics = font.metrics(Size::unscaled(), place);
    let widths = font.glyph_metrics(Size::unscaled(), place);
    let outlines = font.outline_glyphs();
    let letters = font.charmap();
    let cap = capital_height(font)
        .or(metrics.cap_height.filter(|h| *h > 0.0).map(f64::from))
        .unwrap_or(f64::from(metrics.units_per_em) * 0.7);
    let scale = spec.height_mm / cap;
    let leading = f64::from(metrics.ascent - metrics.descent + metrics.leading);
    let line_step = leading * scale + spec.line_spacing_mm;
    let text = if spec.uppercase {
        text.to_uppercase()
    } else {
        text.to_owned()
    };
    let lines: Vec<&str> = text.lines().collect();
    let last_line = lines.len().saturating_sub(1) as f64;
    let first_baseline = match spec.align_y {
        AlignY::Top => -spec.height_mm,
        AlignY::Middle => (last_line * line_step - spec.height_mm) / 2.0,
        AlignY::Baseline => 0.0,
    };
    // Lean the letters when the family has no italic face.
    let slant = if spec.italic && font.attributes().style == Style::Normal {
        Affine::new([1.0, 0.0, 0.2, 1.0, 0.0, 0.0])
    } else {
        Affine::IDENTITY
    };
    let mut out = BezPath::new();
    for (row, line) in lines.iter().enumerate() {
        let mut pen = Pen {
            path: BezPath::new(),
            place: Affine::IDENTITY,
        };
        let mut x = 0.0;
        for ch in line.chars() {
            let glyph = letters.map(ch).unwrap_or_default();
            pen.place = Affine::translate((x, 0.0)) * Affine::scale(scale) * slant;
            if let Some(outline) = outlines.get(glyph) {
                let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
                // A damaged letter is left out; the others still show.
                let _ = outline.draw(settings, &mut pen);
            }
            let advance = widths.advance_width(glyph).unwrap_or_default();
            x += f64::from(advance) * scale + spec.letter_spacing_mm;
        }
        let width = (x - spec.letter_spacing_mm).max(0.0);
        let shift = match spec.align_x {
            AlignX::Left => 0.0,
            AlignX::Center => -width / 2.0,
            AlignX::Right => -width,
        };
        let y = first_baseline - row as f64 * line_step + spec.baseline_offset_mm;
        out.extend((Affine::translate((shift, y)) * pen.path).iter());
    }
    if spec.welded {
        let region = Region::from_polylines(&flatten(&out, 0.01), FillRule::NonZero);
        if !region.is_empty() {
            out = region.to_bezpath();
        }
    }
    if spec.bend_deg.abs() >= 0.5 {
        out = bend(&out, spec.bend_deg);
    }
    out
}

/// Wraps the path around an arc centered on its middle.
fn bend(path: &BezPath, angle_deg: f64) -> BezPath {
    let bounds = path.bounding_box();
    if bounds.width() < 1e-6 {
        return path.clone();
    }
    let radius = bounds.width() / angle_deg.to_radians();
    let middle = bounds.center().x;
    let warp = |p: Point| {
        let a = (p.x - middle) / radius;
        Point::new(
            middle + (radius + p.y) * a.sin(),
            (radius + p.y) * a.cos() - radius,
        )
    };
    let mut lines = flatten(path, 0.01);
    for line in &mut lines {
        let dense: Vec<Point> = line
            .segments()
            .flat_map(|(a, b)| {
                let steps = (a.distance(b) / 0.5).ceil().clamp(1.0, 500.0) as u32;
                (0..steps).map(move |i| a.lerp(b, f64::from(i) / f64::from(steps)))
            })
            .map(warp)
            .collect();
        line.points = dense;
    }
    polylines_to_bezpath(&lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(text: &str) -> TextSpec {
        TextSpec {
            text: text.into(),
            ..TextSpec::default()
        }
    }

    #[test]
    fn capital_height_is_respected() {
        let book = FontBook::system();
        if book.families().is_empty() {
            return; // Bare build machine without fonts.
        }
        let path = book.outline(&spec("H"), "H").unwrap();
        assert!((path.bounding_box().height() - 10.0).abs() < 0.3);
        let mut two = spec("H\nH");
        two.align_x = AlignX::Center;
        two.align_y = AlignY::Middle;
        let b = book.outline(&two, "H\nH").unwrap().bounding_box();
        assert!(b.center().to_vec2().hypot() < 0.6, "{b:?}");
        let mut bent = spec("CutBeam");
        bent.bend_deg = 180.0;
        bent.welded = true;
        let outline = book.outline(&bent, "CutBeam").unwrap();
        assert!(outline.bounding_box().is_finite());
    }

    #[test]
    fn every_font_with_an_h_gets_the_right_height() {
        let book = FontBook::system();
        for face in book.db.faces() {
            let height = book.db.with_face_data(face.id, |data, index| {
                let font = FontRef::from_index(data, index).ok()?;
                capital_height(&font)?;
                Some(layout(&font, &spec("H"), "H").bounding_box().height())
            });
            if let Some(Some(height)) = height {
                assert!(
                    (height - 10.0).abs() < 0.01,
                    "{:?}: {height}",
                    face.families
                );
            }
        }
    }

    #[test]
    fn bad_settings_are_errors() {
        let book = FontBook::from_database(fontdb::Database::new());
        assert_eq!(book.outline(&spec("A"), "A"), Err(TextError::NoFont));
        assert_eq!(spec("  ").validate(), Err(TextError::Empty));
        let mut bad = spec("A");
        bad.height_mm = f64::NAN;
        assert_eq!(bad.validate(), Err(TextError::BadSetting("height_mm")));
    }
}
