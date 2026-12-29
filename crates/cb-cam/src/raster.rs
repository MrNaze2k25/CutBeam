//! Engraving pictures row by row.

use crate::fill::{RowWriter, Span};
use crate::screen::Screen;
use crate::toolpath::Builder;
use crate::{CamError, MAX_MOVES};
use cb_core::kurbo::{Affine, Point, Rect, Shape as _};
use cb_core::{CutLayer, DitherMode, ImageData};
use cb_io::dither::dither;

/// Dots of one engraving, before any is burnt.
const MAX_DOTS: f64 = 200_000_000.0;

pub(crate) fn engrave(
    builder: &mut Builder,
    image: &ImageData,
    place: Affine,
    layer: &CutLayer,
    limits: Option<Rect>,
) -> Result<(), CamError> {
    let to_bed = Affine::rotate(layer.fill_angle_deg.to_radians());
    let to_frame = to_bed.inverse() * place;
    let frame = Rect::from_center_size(Point::ZERO, (image.width_mm, image.height_mm));
    let area = (to_frame * frame.to_path(0.1)).bounding_box();
    let step = layer.interval_mm;
    let columns = (area.width() / step).round().max(1.0);
    let rows = (area.height() / step).round().max(1.0);
    if columns * rows > MAX_DOTS {
        return Err(builder.too_large());
    }
    let grid = Grid {
        image,
        gray: image.adjusted_pixels(),
        to_picture: to_frame.inverse(),
        origin: Point::new(area.x0, area.y1),
        dot: (area.width() / columns, area.height() / rows),
    };
    let (columns, rows) = (columns as usize, rows as usize);
    let dots = grid.dots(columns, rows);
    let power = |gray: u8| -> f64 {
        if gray == 255 {
            0.0
        } else if image.dither == DitherMode::Grayscale {
            let dark = f64::from(255 - gray) / 255.0;
            layer.min_power_pct + (layer.max_power_pct - layer.min_power_pct) * dark
        } else {
            layer.max_power_pct
        }
    };
    let mut writer = RowWriter::new(layer, to_bed, limits);
    for (row, line) in dots.chunks(columns).enumerate() {
        let y = grid.origin.y - (row as f64 + 0.5) * grid.dot.1;
        let spans = runs(line, grid.origin.x, grid.dot.0, power);
        if builder.moves.len() + spans.len() * 2 > MAX_MOVES {
            return Err(builder.too_large());
        }
        writer.row(builder, y, &spans)?;
    }
    Ok(())
}

/// Joins neighbouring dots of the same power.
fn runs(line: &[u8], x0: f64, dot: f64, power: impl Fn(u8) -> f64) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut start = 0;
    for i in 1..=line.len() {
        if i < line.len() && line[i] == line[start] {
            continue;
        }
        let level = power(line[start]);
        if level > 0.0 {
            spans.push((x0 + start as f64 * dot, x0 + i as f64 * dot, level));
        }
        start = i;
    }
    spans
}

/// The dots of a picture, as the laser will burn them.
#[derive(Debug, Clone, PartialEq)]
pub struct Dots {
    pub columns: usize,
    pub rows: usize,
    /// First row at the top. 0 burns, 255 does not.
    pub gray: Vec<u8>,
    /// Real distance between two dots.
    pub step_mm: f64,
}

/// Dots of an upright picture, for a view on screen. The distance is raised
/// when there would be more than `most` of them.
pub fn picture_dots(image: &ImageData, interval_mm: f64, most: f64) -> Dots {
    let wanted = (image.width_mm * image.height_mm / most.max(1.0)).sqrt();
    let step = interval_mm.max(wanted).max(1e-3);
    let columns = (image.width_mm / step).round().max(1.0);
    let rows = (image.height_mm / step).round().max(1.0);
    let grid = Grid {
        image,
        gray: image.adjusted_pixels(),
        to_picture: Affine::IDENTITY,
        origin: Point::new(-image.width_mm / 2.0, image.height_mm / 2.0),
        dot: (image.width_mm / columns, image.height_mm / rows),
    };
    let (columns, rows) = (columns as usize, rows as usize);
    Dots {
        columns,
        rows,
        gray: grid.dots(columns, rows),
        step_mm: step,
    }
}

struct Grid<'a> {
    image: &'a ImageData,
    gray: Vec<u8>,
    /// From the sweep frame to the centered picture.
    to_picture: Affine,
    /// Top left corner of the first dot.
    origin: Point,
    dot: (f64, f64),
}

impl Grid<'_> {
    /// What to burn: 0 burns, 255 does not.
    fn dots(&self, columns: usize, rows: usize) -> Vec<u8> {
        let gray = self.sample(columns, rows);
        if !self.image.dither.has_lines() {
            return dither(&gray, columns, rows, self.image.dither);
        }
        // The lines belong to the picture: they turn and grow with it, but
        // their distance is the one on the material.
        let scale = self.to_picture.determinant().abs().sqrt().max(1e-9);
        let screen = Screen::new(self.image, self.dot.0.max(self.dot.1));
        screen.draw(&gray, columns, |column, row| {
            let p = Point::new(
                self.origin.x + (column as f64 + 0.5) * self.dot.0,
                self.origin.y - (row as f64 + 0.5) * self.dot.1,
            );
            ((self.to_picture * p).to_vec2() / scale).to_point()
        })
    }

    /// Average gray under each dot. Outside the picture is white.
    fn sample(&self, columns: usize, rows: usize) -> Vec<u8> {
        let pixels_per_dot = {
            let px = self.image.width_mm / f64::from(self.image.width_px);
            let along =
                self.to_picture * Point::new(self.dot.0, 0.0) - self.to_picture * Point::ZERO;
            along.hypot() / px
        };
        let probes = pixels_per_dot.ceil().clamp(1.0, 8.0) as u32;
        let mut out = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                let mut sum = 0u32;
                for i in 0..probes * probes {
                    let part = |n: u32| (f64::from(n) + 0.5) / f64::from(probes);
                    let p = Point::new(
                        self.origin.x + (column as f64 + part(i % probes)) * self.dot.0,
                        self.origin.y - (row as f64 + part(i / probes)) * self.dot.1,
                    );
                    sum += u32::from(self.pixel(self.to_picture * p));
                }
                // An average of bytes is a byte.
                out.push((sum / (probes * probes)) as u8);
            }
        }
        out
    }

    fn pixel(&self, p: Point) -> u8 {
        let image = self.image;
        let x = ((p.x / image.width_mm + 0.5) * f64::from(image.width_px)).floor();
        let y = ((0.5 - p.y / image.height_mm) * f64::from(image.height_px)).floor();
        let inside = (0.0..f64::from(image.width_px)).contains(&x)
            && (0.0..f64::from(image.height_px)).contains(&y);
        if !inside {
            return 255;
        }
        let index = y as usize * image.width_px as usize + x as usize;
        self.gray.get(index).copied().unwrap_or(255)
    }
}
