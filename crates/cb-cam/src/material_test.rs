//! A grid of squares burnt with different settings, to find the right ones for
//! a material.

use crate::options::JobOptions;
use crate::toolpath::{Block, Builder, Toolpath, finish};
use crate::{CamError, MAX_MOVES, fill};
use cb_core::geom::{DEFAULT_TOLERANCE_MM, FillRule, Region, flatten};
use cb_core::kurbo::{Affine, Rect, Shape as _};
use cb_core::{AlignX, AlignY, CutLayer, CutMode, FontBook, LayerId, TextSpec};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialTest {
    /// One column per power, in percent.
    pub power_pct: (f64, f64),
    pub columns: u32,
    /// One row per speed.
    pub speed_mm_min: (f64, f64),
    pub rows: u32,
    pub cell_mm: f64,
    pub gap_mm: f64,
    /// Outline only, to test cutting instead of engraving.
    pub cut: bool,
    pub passes: u32,
    pub interval_mm: f64,
    pub air_assist: bool,
    /// Write the values next to the grid.
    pub labels: bool,
    pub label_power_pct: f64,
    pub label_speed_mm_min: f64,
}

impl Default for MaterialTest {
    fn default() -> Self {
        Self {
            power_pct: (20.0, 100.0),
            columns: 5,
            speed_mm_min: (1000.0, 6000.0),
            rows: 5,
            cell_mm: 8.0,
            gap_mm: 3.0,
            cut: false,
            passes: 1,
            interval_mm: 0.1,
            air_assist: false,
            labels: true,
            label_power_pct: 40.0,
            label_speed_mm_min: 2000.0,
        }
    }
}

fn step(range: (f64, f64), index: u32, count: u32) -> f64 {
    if count < 2 {
        return range.0;
    }
    range.0 + (range.1 - range.0) * f64::from(index) / f64::from(count - 1)
}

impl MaterialTest {
    const LABEL_MM: f64 = 2.5;

    fn margin(&self) -> f64 {
        if self.labels { 14.0 } else { 0.0 }
    }

    /// Power and speed of a square.
    pub fn values(&self, column: u32, row: u32) -> (f64, f64) {
        (
            step(self.power_pct, column, self.columns),
            step(self.speed_mm_min, row, self.rows),
        )
    }

    /// Size of the whole test, labels included.
    pub fn size(&self) -> (f64, f64) {
        let side = |n: u32| f64::from(n) * (self.cell_mm + self.gap_mm) - self.gap_mm;
        (
            side(self.columns) + self.margin(),
            side(self.rows) + self.margin(),
        )
    }

    fn validate(&self) -> Result<(), CamError> {
        if !((1..=20).contains(&self.columns) && (1..=20).contains(&self.rows)) {
            return Err(CamError::BadOption("rows and columns"));
        }
        if !((1.0..=200.0).contains(&self.cell_mm) && (0.0..=200.0).contains(&self.gap_mm)) {
            return Err(CamError::BadOption("cell size"));
        }
        Ok(())
    }

    fn layer(&self, power: f64, speed: f64) -> Result<CutLayer, CamError> {
        let mut layer = CutLayer::new(LayerId::DEFAULT);
        layer.mode = if self.cut {
            CutMode::Line
        } else {
            CutMode::Fill
        };
        layer.max_power_pct = power;
        layer.speed_mm_per_min = speed;
        layer.interval_mm = self.interval_mm;
        layer.air_assist = self.air_assist;
        layer.passes = self.passes;
        layer.validate()?;
        Ok(layer)
    }

    /// Moves of the test, lower left corner at `(x, y)` on the bed.
    pub fn toolpath(&self, x: f64, y: f64, options: &JobOptions) -> Result<Toolpath, CamError> {
        self.validate()?;
        options.validate()?;
        let mut toolpath = Toolpath::default();
        let mut at = options.zero_on_bed();
        let mut add = |layer: &CutLayer, draw: &dyn Fn(&mut Builder) -> Result<(), CamError>| {
            for pass in 1..=layer.passes {
                let budget = MAX_MOVES.saturating_sub(toolpath.move_count());
                let mut builder = Builder::new(layer, at, budget);
                draw(&mut builder)?;
                at = builder.at;
                toolpath.blocks.push(Block {
                    layer: layer.id,
                    pass,
                    air_assist: layer.air_assist,
                    depth_mm: 0.0,
                    moves: builder.moves,
                });
            }
            Ok::<(), CamError>(())
        };
        let origin = (x + self.margin(), y + self.margin());
        let pitch = self.cell_mm + self.gap_mm;
        if self.labels {
            let mut layer = self.layer(self.label_power_pct, self.label_speed_mm_min)?;
            layer.passes = 1;
            let area = self.label_area(origin, pitch)?;
            add(&layer, &|b| {
                fill::sweep(b, &area, &layer, Some(options.bed.rect()))
            })?;
        }
        // The lightest cells first: heat builds up slowly.
        for row in (0..self.rows).rev() {
            for column in 0..self.columns {
                let layer = self.layer(
                    step(self.power_pct, column, self.columns),
                    step(self.speed_mm_min, row, self.rows),
                )?;
                let left = origin.0 + f64::from(column) * pitch;
                let bottom = origin.1 + f64::from(row) * pitch;
                let cell = Rect::new(left, bottom, left + self.cell_mm, bottom + self.cell_mm);
                let lines = flatten(&cell.to_path(0.1), DEFAULT_TOLERANCE_MM);
                let area = Region::from_polylines(&lines, FillRule::EvenOdd);
                add(&layer, &|b| {
                    if !self.cut {
                        return fill::sweep(b, &area, &layer, Some(options.bed.rect()));
                    }
                    b.rapid(cell.origin())?;
                    for corner in [
                        (cell.x1, cell.y0),
                        (cell.x1, cell.y1),
                        (cell.x0, cell.y1),
                        (cell.x0, cell.y0),
                    ] {
                        b.cut(corner.into(), layer.max_power_pct)?;
                    }
                    Ok(())
                })?;
            }
        }
        finish(toolpath, options)
    }

    fn label_area(&self, origin: (f64, f64), pitch: f64) -> Result<Region, CamError> {
        let book = FontBook::system();
        let mut lines = Vec::new();
        let half = self.cell_mm / 2.0;
        let columns = (0..self.columns).map(|i| {
            let power = step(self.power_pct, i, self.columns);
            let place = (origin.0 + f64::from(i) * pitch + half, origin.1 - 2.0);
            (format!("{power:.0}%"), AlignX::Center, AlignY::Top, place)
        });
        let rows = (0..self.rows).map(|i| {
            let speed = step(self.speed_mm_min, i, self.rows);
            let place = (origin.0 - 2.0, origin.1 + f64::from(i) * pitch + half);
            (format!("{speed:.0}"), AlignX::Right, AlignY::Middle, place)
        });
        for (text, align_x, align_y, place) in columns.chain(rows) {
            let spec = TextSpec {
                text,
                height_mm: Self::LABEL_MM,
                align_x,
                align_y,
                ..TextSpec::default()
            };
            let path = Affine::translate(place) * book.outline(&spec, &spec.text)?;
            lines.extend(flatten(&path, DEFAULT_TOLERANCE_MM));
        }
        Ok(Region::from_polylines(&lines, FillRule::NonZero))
    }
}
