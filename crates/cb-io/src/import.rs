use crate::{IoError, dxf, file, pdf, picture, svg};
use cb_core::cutout::Tint;
use cb_core::kurbo::{Affine, Rect};
use cb_core::shape::bounds_of;
use cb_core::{Command, LayerId, NewShape, Shape, ShapeId, ShapeKind};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    Svg,
    Dxf,
    Pdf,
    Picture,
}

impl ImportKind {
    pub const EXTENSIONS: [&'static str; 11] = [
        "svg", "dxf", "pdf", "ai", "png", "jpg", "jpeg", "bmp", "webp", "heic", "heif",
    ];
    pub const PICTURES: [&'static str; 7] = ["png", "jpg", "jpeg", "bmp", "webp", "heic", "heif"];

    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "svg" => Some(Self::Svg),
            "dxf" => Some(Self::Dxf),
            // Illustrator writes a PDF in its files, unless told not to.
            "pdf" | "ai" => Some(Self::Pdf),
            other => Self::PICTURES.contains(&other).then_some(Self::Picture),
        }
    }
}

/// Shapes read from a file, in millimetres with Y up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imported {
    pub shapes: Vec<NewShape>,
    /// Layers whose artwork is only filled in the file, never stroked.
    pub filled_layers: Vec<LayerId>,
    /// Things in the file that CutBeam cannot show, by kind.
    pub skipped: Vec<(String, usize)>,
    /// Colours of a photo. A project only keeps its grays.
    pub tint: Option<Tint>,
}

impl Imported {
    pub(crate) fn skip(&mut self, kind: &str) {
        match self.skipped.iter_mut().find(|(k, _)| k == kind) {
            Some((_, count)) => *count += 1,
            None => self.skipped.push((kind.to_owned(), 1)),
        }
    }

    pub fn bounds(&self) -> Option<Rect> {
        let shapes: Vec<Shape> = self
            .shapes
            .iter()
            .map(|s| Shape {
                id: ShapeId(0),
                name: String::new(),
                layer: s.layer,
                transform: s.transform,
                kind: s.kind.clone(),
                tabs: vec![],
            })
            .collect();
        bounds_of(&shapes)
    }

    /// Moves the whole drawing, keeping its parts in place.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        for shape in &mut self.shapes {
            let affine = Affine::translate((dx, dy)) * Affine::new(shape.transform);
            shape.transform = affine.as_coeffs();
        }
    }

    pub fn into_command(self) -> Command {
        Command::AddShapes {
            shapes: self.shapes,
        }
    }
}

/// Reads a drawing or a picture. `dpi` sizes pictures.
pub fn import_file(path: &Path, dpi: f64) -> Result<Imported, IoError> {
    let kind = ImportKind::from_path(path).ok_or_else(|| {
        let extension = path.extension().unwrap_or_default();
        IoError::UnknownType(extension.to_string_lossy().into_owned())
    })?;
    let data = file::read(path)?;
    match kind {
        ImportKind::Svg => svg::import(&data),
        ImportKind::Dxf => dxf::import(&data),
        ImportKind::Pdf => pdf::import(data),
        ImportKind::Picture => {
            let (image, tint) = picture::decode_with_colors(&data, dpi)?;
            let mut shape = NewShape::new(LayerId::DEFAULT, ShapeKind::Image(image));
            shape.name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(Imported {
                shapes: vec![shape],
                tint,
                ..Imported::default()
            })
        }
    }
}

/// Gives a layer to each colour of a file: the matching one when it exists,
/// otherwise the next free one.
#[derive(Default)]
pub(crate) struct LayerPicker {
    known: Vec<([u8; 3], LayerId)>,
}

impl LayerPicker {
    pub fn pick(&mut self, color: [u8; 3]) -> LayerId {
        if let Some((_, layer)) = self.known.iter().find(|(c, _)| *c == color) {
            return *layer;
        }
        let used = |id: LayerId| self.known.iter().any(|(_, l)| *l == id);
        let exact = LayerId::all().find(|id| id.default_color() == color);
        let layer = match exact {
            Some(id) => id,
            None if color == [0; 3] => LayerId::DEFAULT,
            None => LayerId::all()
                .skip(1)
                .find(|id| !id.is_guide_layer() && !used(*id))
                .unwrap_or(LayerId::DEFAULT),
        };
        self.known.push((color, layer));
        layer
    }
}
