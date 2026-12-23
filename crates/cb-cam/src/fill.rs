//! `Fill` (parallel sweeps) and `OffsetFill` (rings).

use crate::CamError;
use crate::toolpath::Builder;
use cb_core::CutLayer;
use cb_core::geom::{Join, Region};
use cb_core::kurbo::{Affine, Point, Rect};

const MAX_ROWS: f64 = 1_000_000.0;
/// Rings of an offset fill. At 0.01 mm it still covers a 4 m wide part.
const MAX_RINGS: usize = 200_000;

/// Burnt part of a row: start, end, power in percent.
pub(crate) type Span = (f64, f64, f64);

pub(crate) fn sweep(
    builder: &mut Builder,
    area: &Region,
    layer: &CutLayer,
    limits: Option<Rect>,
) -> Result<(), CamError> {
    let angles = [layer.fill_angle_deg, layer.fill_angle_deg + 90.0];
    let count = if layer.cross_hatch { 2 } else { 1 };
    for angle in &angles[..count] {
        sweep_at(builder, area, layer, angle.to_radians(), limits)?;
    }
    Ok(())
}

fn sweep_at(
    builder: &mut Builder,
    area: &Region,
    layer: &CutLayer,
    angle: f64,
    limits: Option<Rect>,
) -> Result<(), CamError> {
    // Work in a frame where the sweeps are horizontal.
    let to_frame = Affine::rotate(-angle);
    let edges: Vec<(Point, Point)> = area
        .contours()
        .flat_map(|c| c.segments().collect::<Vec<_>>())
        .map(|(a, b)| (to_frame * a, to_frame * b))
        .collect();
    let low = edges.iter().map(|e| e.0.y).fold(f64::INFINITY, f64::min);
    let high = edges
        .iter()
        .map(|e| e.0.y)
        .fold(f64::NEG_INFINITY, f64::max);
    if edges.is_empty() || high - low <= 0.0 {
        return Ok(());
    }
    let step = layer.interval_mm;
    let rows = ((high - low) / step).ceil().max(1.0);
    if rows > MAX_ROWS {
        return Err(builder.too_large());
    }
    // Rows sit in the middle of their strip.
    let first = low + ((high - low) - (rows - 1.0) * step) / 2.0;
    let mut crossings: Vec<Vec<f64>> = vec![Vec::new(); rows as usize];
    for (a, b) in &edges {
        let (bottom, top) = if a.y < b.y { (a, b) } else { (b, a) };
        // Half open range, so a corner counts once.
        let from = ((bottom.y - first) / step).ceil().max(0.0) as usize;
        let to = ((top.y - first) / step).ceil().clamp(0.0, rows) as usize;
        for (row, xs) in crossings.iter_mut().enumerate().take(to).skip(from) {
            let y = first + row as f64 * step;
            let t = (y - bottom.y) / (top.y - bottom.y);
            xs.push(bottom.x + (top.x - bottom.x) * t);
        }
    }
    let mut writer = RowWriter::new(layer, Affine::rotate(angle), limits);
    for (row, mut xs) in crossings.into_iter().enumerate() {
        xs.sort_by(f64::total_cmp);
        let spans: Vec<Span> = xs
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|[a, b]| b - a > 1e-4)
            .map(|[a, b]| (*a, *b, layer.max_power_pct))
            .collect();
        writer.row(builder, first + row as f64 * step, &spans)?;
    }
    Ok(())
}

/// Writes rows back and forth, with run-ups at each end.
pub(crate) struct RowWriter {
    to_bed: Affine,
    from_bed: Affine,
    limits: Option<Rect>,
    overscan: f64,
    bidirectional: bool,
    /// Shift of the rows that go backwards.
    back_shift: f64,
    reverse: bool,
}

impl RowWriter {
    pub fn new(layer: &CutLayer, to_bed: Affine, limits: Option<Rect>) -> Self {
        Self {
            to_bed,
            from_bed: to_bed.inverse(),
            limits,
            overscan: layer.overscan_mm,
            bidirectional: layer.bidirectional,
            back_shift: layer.scan_offset_mm,
            reverse: false,
        }
    }

    pub fn row(&mut self, builder: &mut Builder, y: f64, spans: &[Span]) -> Result<(), CamError> {
        if spans.is_empty() {
            return Ok(());
        }
        // Long empty stretches are crossed at full speed.
        let jump = (self.overscan * 4.0).max(10.0);
        let mut groups: Vec<&[Span]> = Vec::new();
        let mut start = 0;
        for i in 1..=spans.len() {
            if i == spans.len() || spans[i].0 - spans[i - 1].1 > jump {
                groups.push(&spans[start..i]);
                start = i;
            }
        }
        if self.reverse {
            groups.reverse();
        }
        for group in groups {
            self.group(builder, y, group)?;
        }
        if self.bidirectional {
            self.reverse = !self.reverse;
        }
        Ok(())
    }

    fn group(&self, builder: &mut Builder, y: f64, spans: &[Span]) -> Result<(), CamError> {
        let shift = if self.reverse { self.back_shift } else { 0.0 };
        let at = |x: f64| self.to_bed * Point::new(x + shift, y);
        let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
            return Ok(());
        };
        let low = self.run_up(first.0, y, -self.overscan);
        let high = self.run_up(last.1, y, self.overscan);
        if self.reverse {
            builder.rapid(at(high))?;
            for (a, b, power) in spans.iter().rev() {
                builder.cut(at(*b), 0.0)?;
                builder.cut(at(*a), *power)?;
            }
            builder.cut(at(low), 0.0)
        } else {
            builder.rapid(at(low))?;
            for (a, b, power) in spans {
                builder.cut(at(*a), 0.0)?;
                builder.cut(at(*b), *power)?;
            }
            builder.cut(at(high), 0.0)
        }
    }

    /// End of the run-up, shortened when it would leave the bed.
    fn run_up(&self, x: f64, y: f64, length: f64) -> f64 {
        let Some(bed) = self.limits else {
            return x + length;
        };
        let start = self.to_bed * Point::new(x, y);
        let end = self.to_bed * Point::new(x + length, y);
        if !bed.contains(start) {
            return x;
        }
        let mut part: f64 = 1.0;
        for (s, e, low, high) in [
            (start.x, end.x, bed.x0, bed.x1),
            (start.y, end.y, bed.y0, bed.y1),
        ] {
            if e < low {
                part = part.min((low - s) / (e - s));
            } else if e > high {
                part = part.min((high - s) / (e - s));
            }
        }
        (self.from_bed * start.lerp(end, part.clamp(0.0, 1.0))).x
    }
}

/// Rings from the outside to the middle.
pub(crate) fn rings(
    builder: &mut Builder,
    area: &Region,
    layer: &CutLayer,
) -> Result<(), CamError> {
    let step = layer.interval_mm;
    let mut region = area.offset(-step / 2.0, Join::Miter);
    let mut size = f64::INFINITY;
    for _ in 0..MAX_RINGS {
        let next_size = region.area();
        // Also stops if rounding ever keeps the area from shrinking.
        if region.is_empty() || next_size >= size || next_size <= 0.0 {
            break;
        }
        size = next_size;
        for contour in region.contours() {
            let Some(start) = contour.points.first().copied() else {
                continue;
            };
            builder.rapid(start)?;
            for p in contour.points.iter().skip(1).copied().chain([start]) {
                builder.cut(p, layer.max_power_pct)?;
            }
        }
        region = region.offset(-step, Join::Miter);
    }
    Ok(())
}
