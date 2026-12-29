//! One drawing, many pieces: each row of a table gives its own texts and its
//! own picture.

use crate::{IoError, import_file};
use cb_core::kurbo::{Affine, Rect};
use cb_core::photo::{PhotoStyle, propose};
use cb_core::shape::bounds_of;
use cb_core::{Command, ImageData, NewShape, Project, Shape, ShapeId, ShapeKind, VariableData};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub const MAX_PIECES: usize = 1000;
const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "svg", "bmp", "webp", "heic", "heif"];

#[derive(Debug, Clone, PartialEq)]
pub struct SeriesOptions {
    /// Column of the table that names the picture, counted from 0.
    pub picture_column: Option<usize>,
    /// Where the pictures are.
    pub folder: PathBuf,
    /// Rows to make, counted from 0, the last one included.
    pub rows: (usize, usize),
    pub gap_mm: f64,
    pub margin_mm: f64,
    /// Find the best settings of each photo.
    pub tune: bool,
    pub lightens: bool,
    pub interval_mm: f64,
    /// Name of the new pages, followed by their number.
    pub page_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// Adds the pages. The model stays where it is.
    pub command: Command,
    pub pieces: usize,
    pub pages: usize,
    /// Pictures that could not be read. Their piece keeps the one of the
    /// model.
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SeriesError {
    #[error("no shape is selected")]
    NothingSelected,
    #[error("the table has no row")]
    NoRows,
    #[error("a series holds at most {MAX_PIECES} pieces")]
    TooMany,
    #[error("select a picture with the model: it shows where the others go")]
    NoPicture,
    #[error("the model is larger than the bed")]
    TooLarge,
}

/// Path of a picture named in the table. It must stay in the folder.
fn locate(folder: &Path, name: &str) -> Option<PathBuf> {
    let name = Path::new(name.trim());
    let plain = name.components().all(|c| matches!(c, Component::Normal(_)));
    if !plain || name.as_os_str().is_empty() {
        return None;
    }
    let path = folder.join(name);
    if path.is_file() {
        return Some(path);
    }
    EXTENSIONS
        .iter()
        // Not `with_extension`: "mr. smith" has no extension.
        .map(|e| {
            let mut file = path.clone().into_os_string();
            file.push(format!(".{e}"));
            PathBuf::from(file)
        })
        .find(|p| p.is_file())
}

/// Picture of a piece, as large as the one of the model.
fn load(path: &Path, frame: &ImageData, o: &SeriesOptions) -> Result<ShapeKind, IoError> {
    let imported = import_file(path, 254.0)?;
    let (width, height) = (frame.width_mm, frame.height_mm);
    if let [
        NewShape {
            kind: ShapeKind::Image(image),
            ..
        },
    ] = &imported.shapes[..]
    {
        let scale = (width / image.width_mm).min(height / image.height_mm);
        let sized = ImageData {
            width_px: image.width_px,
            height_px: image.height_px,
            width_mm: image.width_mm * scale,
            height_mm: image.height_mm * scale,
            pixels: Arc::clone(&image.pixels),
            // The one of the model is about another picture.
            mask: None,
            ..frame.clone()
        };
        return Ok(ShapeKind::Image(if o.tune {
            propose(&sized, PhotoStyle::Natural, o.lightens, o.interval_mm).image
        } else {
            sized
        }));
    }
    // A drawing: its shapes go in the same frame, on the same layer.
    let bounds = imported.bounds().ok_or(IoError::Empty)?;
    let scale = (width / bounds.width().max(1e-6)).min(height / bounds.height().max(1e-6));
    let fit = Affine::scale(scale) * Affine::translate(-bounds.center().to_vec2());
    let mut path = cb_core::kurbo::BezPath::new();
    for shape in &imported.shapes {
        let one = fit * Affine::new(shape.transform) * shape.kind.local_path();
        path.extend(one.iter());
    }
    Ok(ShapeKind::Path { path })
}

fn has_picture(kind: &ShapeKind) -> bool {
    match kind {
        ShapeKind::Image(_) => true,
        ShapeKind::Group { children } => children.iter().any(|c| has_picture(&c.kind)),
        _ => false,
    }
}

/// Same shape with the texts of a row. The first picture met is replaced.
/// `None` when nothing is left, for example a text without a value.
fn fill_in(
    kind: &ShapeKind,
    data: &VariableData,
    picture: &mut dyn FnMut(&ImageData) -> Option<ShapeKind>,
) -> Option<ShapeKind> {
    match kind {
        ShapeKind::Text(text) => {
            let mut text = text.clone();
            text.spec.text = data.resolve(&text.spec.text);
            (!text.spec.text.trim().is_empty()).then_some(ShapeKind::Text(text))
        }
        ShapeKind::Image(image) => Some(picture(image).unwrap_or_else(|| kind.clone())),
        ShapeKind::Group { children } => {
            let children: Vec<Arc<Shape>> = children
                .iter()
                .filter_map(|c| {
                    let kind = fill_in(&c.kind, data, picture)?;
                    Some(Arc::new(Shape {
                        kind,
                        ..c.as_ref().clone()
                    }))
                })
                .collect();
            (!children.is_empty()).then_some(ShapeKind::Group { children })
        }
        other => Some(other.clone()),
    }
}

/// Rows of the table that can be used.
pub fn row_count(data: &VariableData) -> usize {
    data.csv.len().saturating_sub(1)
}

/// Column that seems to name pictures, from its values.
pub fn guess_picture_column(data: &VariableData) -> Option<usize> {
    let first = data.csv.get(1)?;
    first.iter().position(|v| {
        let v = v.to_ascii_lowercase();
        EXTENSIONS.iter().any(|e| v.ends_with(&format!(".{e}")))
    })
}

/// Makes the pieces of `ids`, on new pages.
pub fn make(project: &Project, ids: &[ShapeId], o: &SeriesOptions) -> Result<Series, SeriesError> {
    let model: Vec<&Shape> = project
        .shapes()
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(AsRef::as_ref)
        .collect();
    let bounds: Rect = bounds_of(model.iter().copied()).ok_or(SeriesError::NothingSelected)?;
    let (first, last) = o.rows;
    let rows = row_count(&project.variables);
    if rows == 0 || first > last || first >= rows {
        return Err(SeriesError::NoRows);
    }
    let last = last.min(rows - 1);
    if last - first >= MAX_PIECES {
        return Err(SeriesError::TooMany);
    }
    if o.picture_column.is_some() && !model.iter().any(|s| has_picture(&s.kind)) {
        return Err(SeriesError::NoPicture);
    }
    let bed = project.bed.rect();
    let fits = |room: f64, size: f64| {
        let count = ((room - 2.0 * o.margin_mm + o.gap_mm + 1e-6) / (size + o.gap_mm)).floor();
        // At most as many as pieces.
        count.clamp(0.0, MAX_PIECES as f64) as usize
    };
    let columns = fits(bed.width(), bounds.width());
    let lines = fits(bed.height(), bounds.height());
    if columns == 0 || lines == 0 {
        return Err(SeriesError::TooLarge);
    }
    let mut missing = Vec::new();
    let mut commands = Vec::new();
    let mut pages = 0;
    let count = last - first + 1;
    let all: Vec<usize> = (first..=last).collect();
    for page in all.chunks(columns * lines) {
        let mut shapes = Vec::new();
        for (place, row) in page.iter().enumerate() {
            let step = i64::try_from(row - first).unwrap_or(0);
            let data = VariableData {
                csv_row: *row,
                serial: project
                    .variables
                    .serial
                    .saturating_add(project.variables.serial_step.saturating_mul(step)),
                ..project.variables.clone()
            };
            let name = o
                .picture_column
                .and_then(|c| data.csv.get(row + 1)?.get(c).cloned());
            let mut used = false;
            let mut picture = |frame: &ImageData| -> Option<ShapeKind> {
                let name = name.as_ref().filter(|_| !used)?;
                used = true;
                let loaded = locate(&o.folder, name).and_then(|p| load(&p, frame, o).ok());
                if loaded.is_none() {
                    missing.push(name.clone());
                }
                loaded
            };
            let (x, y) = (place % columns, place / columns);
            let left = bed.x0 + o.margin_mm + x as f64 * (bounds.width() + o.gap_mm);
            let top = bed.y1 - o.margin_mm - y as f64 * (bounds.height() + o.gap_mm);
            let shift = Affine::translate((left - bounds.x0, top - bounds.y1));
            for shape in &model {
                if let Some(kind) = fill_in(&shape.kind, &data, &mut picture) {
                    shapes.push(NewShape {
                        name: shape.name.clone(),
                        layer: shape.layer,
                        transform: (shift * shape.affine()).as_coeffs(),
                        kind,
                    });
                }
            }
        }
        pages += 1;
        commands.push(Command::AddPage {
            name: format!("{} {pages}", o.page_name),
        });
        commands.push(Command::AddShapes { shapes });
    }
    commands.push(Command::SelectPage {
        index: project.pages.len(),
    });
    Ok(Series {
        command: Command::Batch { commands },
        pieces: count,
        pages,
        missing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cb_core::{CommandRegistry, LayerId, TextShape, TextSpec};

    fn text(value: &str) -> ShapeKind {
        ShapeKind::Text(TextShape {
            spec: TextSpec {
                text: value.into(),
                height_mm: 5.0,
                ..TextSpec::default()
            },
            outline: Default::default(),
        })
    }

    fn table(rows: &[[&str; 2]]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|r| r.iter().map(|v| (*v).to_owned()).collect())
            .collect()
    }

    #[test]
    fn each_piece_gets_its_row() {
        let folder = std::env::temp_dir().join(format!("cutbeam-series-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let shade = |v: u8| ImageData::new(20, 10, 1.0, vec![v; 200]).unwrap();
        std::fs::write(
            folder.join("ana.png"),
            crate::picture::encode_png(&shade(40)).unwrap(),
        )
        .unwrap();
        let logo = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" width="10mm" height="10mm"><path d="M0 0h10v10H0z"/></svg>"#;
        std::fs::write(folder.join("bob.svg"), logo).unwrap();
        let mut project = Project::default();
        let mut registry = CommandRegistry::default();
        project.variables.csv = table(&[
            ["nom", "image"],
            ["Ana", "ana.png"],
            ["Bob", "bob"],
            ["", "../secret.png"],
        ]);
        let shapes = vec![
            NewShape::rect(LayerId::DEFAULT, 0.0, 0.0, 90.0, 40.0),
            NewShape::new(LayerId::Cut(1), text("{csv:1}")).at(5.0, 5.0),
            NewShape::new(LayerId::Cut(1), text("N {serial}")).at(5.0, 15.0),
            NewShape::new(LayerId::Cut(2), ShapeKind::Image(shade(200))).at(70.0, 20.0),
        ];
        let add = Command::AddShapes { shapes };
        let ids = registry.execute(&mut project, add).unwrap().created;
        assert_eq!(guess_picture_column(&project.variables), Some(1));
        let mut o = SeriesOptions {
            picture_column: Some(1),
            folder: folder.clone(),
            rows: (0, 9),
            gap_mm: 5.0,
            margin_mm: 5.0,
            tune: false,
            lightens: false,
            interval_mm: 0.1,
            page_name: "Série".into(),
        };
        let series = make(&project, &ids, &o).unwrap();
        assert_eq!((series.pieces, series.pages), (3, 1));
        assert_eq!(series.missing, ["../secret.png"]);
        registry.execute(&mut project, series.command).unwrap();
        assert_eq!((project.pages.len(), project.active_page), (2, 1));
        // The last piece has no name, so one text less.
        assert_eq!(project.shapes().len(), 11);
        let texts: Vec<&str> = project
            .shapes()
            .iter()
            .filter_map(|s| match &s.kind {
                ShapeKind::Text(t) => Some(t.spec.text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["Ana", "N 001", "Bob", "N 002", "N 003"]);
        let ShapeKind::Image(photo) = &project.shapes()[3].kind else {
            panic!("the first piece has a photo");
        };
        assert_eq!((photo.pixels[0], photo.width_mm), (40, 20.0));
        let logo = project.shapes()[7].bounding_box();
        assert!((logo.width() - 10.0).abs() < 0.01 && (logo.height() - 10.0).abs() < 0.01);
        let bed = project.bed.rect();
        for s in project.shapes() {
            assert!(
                bed.contains_rect(s.bounding_box()),
                "{:?}",
                s.bounding_box()
            );
        }
        // Too large for the bed, then nothing chosen.
        o.margin_mm = 120.0;
        project.active_page = 0;
        assert_eq!(make(&project, &ids, &o), Err(SeriesError::TooLarge));
        assert_eq!(make(&project, &[], &o), Err(SeriesError::NothingSelected));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
