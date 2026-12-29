//! SVG import and export.

use crate::import::{Imported, LayerPicker};
use crate::{IoError, picture};
use base64::{Engine, engine::general_purpose::STANDARD};
use cb_core::kurbo::{Affine, BezPath, Point};
use cb_core::{CutMode, NewShape, Project, ShapeKind};
use std::fmt::Write;
use usvg::tiny_skia_path::PathSegment;

/// CSS pixels per inch.
const SVG_DPI: f64 = 96.0;
const MM_PER_PX: f64 = 25.4 / SVG_DPI;

struct Reader {
    out: Imported,
    layers: LayerPicker,
    /// Layers met with a stroke.
    stroked: Vec<cb_core::LayerId>,
    to_bed: Affine,
    /// Leave out what is filled in white: the paper of a printed page.
    paper: bool,
}

/// Reads the shapes at their printed size, lower left corner at the origin.
pub fn import(data: &[u8]) -> Result<Imported, IoError> {
    read(data, MM_PER_PX, false)
}

/// Same for a page made from a PDF, which counts in points.
pub(crate) fn import_page(data: &[u8]) -> Result<Imported, IoError> {
    read(data, 25.4 / 72.0, true)
}

fn read(data: &[u8], mm: f64, paper: bool) -> Result<Imported, IoError> {
    // Runs only when the drawing holds text.
    let fonts = usvg::FontdbResolver::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        db
    });
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            // A drawing must not open other files on the computer.
            resolve_string: Box::new(|_, _, _| None),
            ..usvg::ImageHrefResolver::default()
        },
        font: &fonts,
    };
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers)
        .map_err(|e| IoError::Svg(e.to_string()))?;
    let height = f64::from(tree.size().height());
    let mut reader = Reader {
        out: Imported::default(),
        layers: LayerPicker::default(),
        stroked: Vec::new(),
        to_bed: Affine::new([mm, 0.0, 0.0, -mm, 0.0, height * mm]),
        paper,
    };
    reader.group(tree.root());
    let mut out = reader.out;
    out.filled_layers = out.shapes.iter().map(|s| s.layer).collect();
    out.filled_layers.sort_unstable();
    out.filled_layers.dedup();
    out.filled_layers.retain(|l| !reader.stroked.contains(l));
    if out.shapes.is_empty() {
        return Err(IoError::Empty);
    }
    Ok(out)
}

fn affine(t: usvg::Transform) -> Affine {
    Affine::new([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from))
}

fn point(p: usvg::tiny_skia_path::Point) -> Point {
    Point::new(f64::from(p.x), f64::from(p.y))
}

fn bezpath(data: &usvg::tiny_skia_path::Path) -> BezPath {
    let mut path = BezPath::new();
    for segment in data.segments() {
        match segment {
            PathSegment::MoveTo(p) => path.move_to(point(p)),
            PathSegment::LineTo(p) => path.line_to(point(p)),
            PathSegment::QuadTo(a, p) => path.quad_to(point(a), point(p)),
            PathSegment::CubicTo(a, b, p) => path.curve_to(point(a), point(b), point(p)),
            PathSegment::Close => path.close_path(),
        }
    }
    path
}

fn paint_color(paint: &usvg::Paint) -> [u8; 3] {
    match paint {
        usvg::Paint::Color(c) => [c.red, c.green, c.blue],
        _ => [0; 3],
    }
}

impl Reader {
    fn group(&mut self, group: &usvg::Group) {
        for node in group.children() {
            match node {
                usvg::Node::Group(g) => self.group(g),
                usvg::Node::Path(p) if p.is_visible() => self.path(p),
                usvg::Node::Image(i) if i.is_visible() => self.image(i),
                usvg::Node::Text(t) => self.group(t.flattened()),
                _ => {}
            }
        }
    }

    fn path(&mut self, source: &usvg::Path) {
        let color = match (source.stroke(), source.fill()) {
            (Some(stroke), _) => paint_color(stroke.paint()),
            (None, Some(fill)) => paint_color(fill.paint()),
            (None, None) => return,
        };
        if self.paper && source.stroke().is_none() && color == [255; 3] {
            return;
        }
        let layer = self.layers.pick(color);
        if source.stroke().is_some() {
            self.stroked.push(layer);
        }
        let place = self.to_bed * affine(source.abs_transform());
        let mut shape = NewShape::path(layer, place * bezpath(source.data()));
        shape.name = source.id().to_owned();
        self.push(shape);
    }

    fn image(&mut self, source: &usvg::Image) {
        let data = match source.kind() {
            usvg::ImageKind::PNG(data) | usvg::ImageKind::JPEG(data) => data,
            usvg::ImageKind::SVG(tree) => {
                let place = self.to_bed;
                self.to_bed = place * affine(source.abs_transform());
                self.group(tree.root());
                self.to_bed = place;
                return;
            }
            _ => return self.out.skip("GIF / WebP"),
        };
        let Ok(image) = picture::decode(data, SVG_DPI) else {
            return self.out.skip("image");
        };
        let (w, h) = (
            f64::from(source.size().width()),
            f64::from(source.size().height()),
        );
        // From the centered, Y up picture to its box in the drawing.
        let fit = Affine::new([
            w / image.width_mm,
            0.0,
            0.0,
            -h / image.height_mm,
            w / 2.0,
            h / 2.0,
        ]);
        let layer = self.layers.pick([0; 3]);
        let mut shape = NewShape::new(layer, ShapeKind::Image(image));
        shape.transform = (self.to_bed * affine(source.abs_transform()) * fit).as_coeffs();
        shape.name = source.id().to_owned();
        self.push(shape);
    }

    fn push(&mut self, shape: NewShape) {
        if shape.validate().is_ok() {
            self.out.shapes.push(shape);
        } else {
            self.out.skip("path");
        }
    }
}

/// Writes the active page at its real size, one SVG element per shape.
pub fn export(project: &Project) -> Result<String, IoError> {
    let (width, height) = (project.bed.width_mm, project.bed.height_mm);
    let flip = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, height]);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\">\n"
    );
    for shape in project.shapes() {
        for leaf in shape.leaves() {
            let Some(layer) = project.layer(leaf.shape.layer) else {
                continue;
            };
            let [r, g, b] = layer.color;
            // Writing to a String cannot fail.
            let _ = match &leaf.shape.kind {
                ShapeKind::Image(image) => {
                    let m = (flip * leaf.affine * Affine::FLIP_Y).as_coeffs();
                    let png = STANDARD.encode(picture::encode_png(image)?);
                    writeln!(
                        out,
                        "  <image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" transform=\"matrix({} {} {} {} {} {})\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,{png}\"/>",
                        -image.width_mm / 2.0,
                        -image.height_mm / 2.0,
                        image.width_mm,
                        image.height_mm,
                        m[0],
                        m[1],
                        m[2],
                        m[3],
                        m[4],
                        m[5],
                    )
                }
                _ => {
                    let d = (flip * leaf.path()).to_svg();
                    let color = format!("#{r:02x}{g:02x}{b:02x}");
                    let filled = matches!(layer.mode, CutMode::Fill | CutMode::OffsetFill);
                    if filled {
                        writeln!(
                            out,
                            "  <path d=\"{d}\" fill=\"{color}\" fill-rule=\"evenodd\"/>"
                        )
                    } else {
                        writeln!(
                            out,
                            "  <path d=\"{d}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"0.1\"/>"
                        )
                    }
                }
            };
        }
    }
    out.push_str("</svg>\n");
    Ok(out)
}
