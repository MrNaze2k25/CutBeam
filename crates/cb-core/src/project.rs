//! The document: bed, layers, pages and variable text data.

use crate::layer::{CutLayer, LayerId, default_layers};
use crate::shape::{Shape, ShapeId, ShapeKind, bounds_of};
use kurbo::Rect;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

/// Version written to `.cutbeam` files.
pub const SCHEMA_VERSION: u32 = 1;

/// Corner where the machine places its zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    FrontLeft,
    FrontRight,
    RearLeft,
    RearRight,
    Center,
}

impl Origin {
    pub const ALL: [Origin; 5] = [
        Self::FrontLeft,
        Self::FrontRight,
        Self::RearLeft,
        Self::RearRight,
        Self::Center,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BedConfig {
    pub width_mm: f64,
    pub height_mm: f64,
    #[serde(default)]
    pub origin: Origin,
}

impl Default for BedConfig {
    fn default() -> Self {
        Self {
            width_mm: 300.0,
            height_mm: 200.0,
            origin: Origin::FrontLeft,
        }
    }
}

impl BedConfig {
    pub fn is_valid(&self) -> bool {
        [self.width_mm, self.height_mm]
            .iter()
            .all(|v| (1.0..=20_000.0).contains(v))
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width_mm, self.height_mm)
    }
}

/// Values used by text tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariableData {
    pub serial: i64,
    pub serial_step: i64,
    /// Zero-padded width of `{serial}`.
    pub serial_digits: u8,
    pub date: String,
    pub time: String,
    /// The first row holds the column names.
    pub csv: Vec<Vec<String>>,
    /// Row in use, 0 being the first one after the names.
    pub csv_row: usize,
}

impl Default for VariableData {
    fn default() -> Self {
        Self {
            serial: 1,
            serial_step: 1,
            serial_digits: 3,
            date: String::new(),
            time: String::new(),
            csv: Vec::new(),
            csv_row: 0,
        }
    }
}

impl VariableData {
    /// Replaces the known tokens and leaves the others as they are.
    pub fn resolve(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let tail = &rest[start..];
            let Some(end) = tail.find('}') else {
                rest = tail;
                break;
            };
            match self.value(&tail[1..end]) {
                Some(value) => out.push_str(&value),
                None => out.push_str(&tail[..=end]),
            }
            rest = &tail[end + 1..];
        }
        out.push_str(rest);
        out
    }

    fn value(&self, token: &str) -> Option<String> {
        match token.split_once(':') {
            None => match token {
                "serial" => Some(self.serial_text(usize::from(self.serial_digits))),
                "date" => Some(self.date.clone()),
                "time" => Some(self.time.clone()),
                _ => None,
            },
            Some(("serial", digits)) => Some(self.serial_text(digits.parse().ok()?)),
            Some(("csv", column)) => self.csv_value(column),
            Some(_) => None,
        }
    }

    fn serial_text(&self, digits: usize) -> String {
        let width = digits.min(20);
        format!("{:0width$}", self.serial)
    }

    fn csv_value(&self, column: &str) -> Option<String> {
        let names = self.csv.first()?;
        let index = names.iter().position(|n| n == column).or_else(|| {
            let number: usize = column.parse().ok()?;
            number.checked_sub(1)
        })?;
        let row = self.csv_row.checked_add(1)?;
        self.csv.get(row)?.get(index).cloned()
    }

    /// Moves to the next piece: serial number and table row.
    pub fn advance(&mut self) {
        self.serial = self.serial.saturating_add(self.serial_step);
        if self.csv_row.saturating_add(2) < self.csv.len() {
            self.csv_row += 1;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    /// Drawing order, the last one on top.
    pub shapes: Vec<Arc<Shape>>,
}

impl Page {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            shapes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub bed: BedConfig,
    /// Key of the machine profile, for example `sculpfun-s30-ultra-11w`.
    #[serde(default)]
    pub machine: Option<String>,
    pub layers: Vec<CutLayer>,
    pub pages: Vec<Page>,
    #[serde(default)]
    pub active_page: usize,
    #[serde(default)]
    pub variables: VariableData,
    #[serde(default)]
    pub(crate) next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            name: String::new(),
            notes: String::new(),
            bed: BedConfig::default(),
            machine: None,
            layers: default_layers(),
            pages: vec![Page::new("1")],
            active_page: 0,
            variables: VariableData::default(),
            next_id: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProjectError {
    #[error("the bed size is not valid")]
    Bed,
    #[error(transparent)]
    Layer(#[from] crate::layer::LayerError),
    #[error("shape {id}: {source}")]
    Shape {
        id: ShapeId,
        source: crate::shape::ShapeError,
    },
}

impl Project {
    /// Shapes of the page being edited.
    pub fn shapes(&self) -> &[Arc<Shape>] {
        self.pages
            .get(self.active_page)
            .map_or(&[], |p| p.shapes.as_slice())
    }

    pub fn shape(&self, id: ShapeId) -> Option<&Arc<Shape>> {
        self.shapes().iter().find(|s| s.id == id)
    }

    pub fn layer(&self, id: LayerId) -> Option<&CutLayer> {
        self.layers.get(id.index())
    }

    /// Box around the given shapes, or around the whole page when `ids` is empty.
    pub fn bounds(&self, ids: &[ShapeId]) -> Option<Rect> {
        let wanted: HashSet<_> = ids.iter().collect();
        bounds_of(
            self.shapes()
                .iter()
                .filter(|s| wanted.is_empty() || wanted.contains(&s.id))
                .map(AsRef::as_ref),
        )
    }

    /// Checks a project read from a file and repairs what can be: missing
    /// layers, page index, duplicate identifiers.
    pub fn sanitize(mut self) -> Result<Self, ProjectError> {
        if !self.bed.is_valid() {
            return Err(ProjectError::Bed);
        }
        let mut layers = default_layers();
        for layer in self.layers {
            layer.validate()?;
            let index = layer.id.index();
            layers[index] = layer;
        }
        self.layers = layers;
        if self.pages.is_empty() {
            self.pages.push(Page::new("1"));
        }
        self.active_page = self.active_page.min(self.pages.len() - 1);
        let mut next = 1;
        for shape in self.pages.iter().flat_map(|p| &p.shapes) {
            shape.validate().map_err(|source| ProjectError::Shape {
                id: shape.id,
                source,
            })?;
            next = next.max(max_id(shape) + 1);
        }
        let mut seen = HashSet::new();
        for shape in self.pages.iter_mut().flat_map(|p| &mut p.shapes) {
            if !seen.insert(shape.id) {
                Arc::make_mut(shape).id = ShapeId(next);
                seen.insert(ShapeId(next));
                next += 1;
            }
        }
        self.next_id = next;
        Ok(self)
    }
}

fn max_id(shape: &Shape) -> u64 {
    // Huge identifiers would overflow the counter; they count as zero.
    let own = Some(shape.id.0)
        .filter(|id| *id < u64::MAX / 2)
        .unwrap_or(0);
    match &shape.kind {
        ShapeKind::Group { children } => children.iter().map(|c| max_id(c)).fold(own, u64::max),
        _ => own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bed_is_300_by_200() {
        let p = Project::default();
        assert_eq!((p.bed.width_mm, p.bed.height_mm), (300.0, 200.0));
        assert_eq!(p.layers.len(), 26);
    }

    #[test]
    fn tokens_are_replaced() {
        let mut v = VariableData {
            date: "2026-01-02".into(),
            csv: vec![
                vec!["name".into(), "size".into()],
                vec!["Ana".into(), "M".into()],
                vec!["Bo".into(), "L".into()],
            ],
            ..VariableData::default()
        };
        assert_eq!(
            v.resolve("{serial}/{serial:5} {date} {csv:name}-{csv:2} {other} {"),
            "001/00001 2026-01-02 Ana-M {other} {"
        );
        v.advance();
        assert_eq!(v.resolve("{serial} {csv:name}"), "002 Bo");
        v.advance();
        assert_eq!(v.resolve("{csv:name}"), "Bo");
    }
}
