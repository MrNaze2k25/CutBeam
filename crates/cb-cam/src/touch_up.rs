//! Burning only the places painted by the user, for example where a cut did not
//! go through.

use crate::toolpath::{Block, Builder, Move, Toolpath};
use crate::{CamError, MAX_MOVES};
use cb_core::kurbo::{Point, Rect, Vec2};
use cb_core::{CutMode, Project};
use std::collections::HashMap;

/// One stroke of the brush, on the bed.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub points: Vec<Point>,
    pub radius_mm: f64,
}

impl Stroke {
    pub fn new(at: Point, radius_mm: f64) -> Self {
        Self {
            points: vec![at],
            radius_mm,
        }
    }

    /// Goes on to `to`. Tiny steps are left out: they change nothing.
    pub fn extend(&mut self, to: Point) {
        let far = self
            .points
            .last()
            .is_none_or(|p| p.distance(to) >= self.radius_mm * 0.2);
        if far {
            self.points.push(to);
        }
    }

    pub fn is_valid(&self) -> bool {
        self.radius_mm.is_finite()
            && self.radius_mm > 0.0
            && !self.points.is_empty()
            && self.points.iter().all(|p| p.is_finite())
    }

    /// The straight parts, or a single dot.
    fn parts(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let dot = self.points.first().filter(|_| self.points.len() == 1);
        dot.map(|p| (*p, *p))
            .into_iter()
            .chain(self.points.windows(2).map(|w| (w[0], w[1])))
    }

    /// True when a round brush at `p` meets this stroke.
    pub fn touches(&self, p: Point, radius_mm: f64) -> bool {
        self.parts()
            .any(|(a, b)| distance(p, a, b) <= self.radius_mm + radius_mm)
    }
}

/// What to burn again.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TouchUp {
    pub strokes: Vec<Stroke>,
    /// Leave the engravings as they are.
    pub cuts_only: bool,
    /// Passes to do, instead of the ones of the layer.
    pub passes: Option<u32>,
}

fn distance(p: Point, a: Point, b: Point) -> f64 {
    let e = b - a;
    let t = ((p - a).dot(e) / e.hypot2().max(1e-12)).clamp(0.0, 1.0);
    p.distance(a + e * t)
}

/// Part of the segment that is less than `radius` away from `a`–`b`, as
/// fractions of its length. That area is convex, so there is one part at most.
fn inside(from: Point, to: Point, a: Point, b: Point, radius: f64) -> Option<(f64, f64)> {
    let mut found: Option<(f64, f64)> = None;
    let mut add = |low: f64, high: f64| {
        let (low, high) = (low.max(0.0), high.min(1.0));
        if low < high {
            let (l, h) = found.unwrap_or((low, high));
            found = Some((l.min(low), h.max(high)));
        }
    };
    let d = to - from;
    let square = d.hypot2();
    if square <= 0.0 {
        return None;
    }
    for center in [a, b] {
        let f = from - center;
        let half = f.dot(d);
        let delta = half * half - square * (f.hypot2() - radius * radius);
        if delta > 0.0 {
            let root = delta.sqrt();
            add((-half - root) / square, (-half + root) / square);
        }
    }
    let axis = b - a;
    let length = axis.hypot();
    if length > 1e-9 {
        // The rectangle between the two discs.
        let along = axis / length;
        let across = Vec2::new(-along.y, along.x);
        let mut span = (0.0_f64, 1.0_f64);
        for (dir, low, high) in [(along, 0.0, length), (across, -radius, radius)] {
            let (start, speed) = ((from - a).dot(dir), d.dot(dir));
            if speed.abs() < 1e-12 {
                if start < low || start > high {
                    span = (1.0, 0.0);
                }
            } else {
                let (u, v) = ((low - start) / speed, (high - start) / speed);
                span = (span.0.max(u.min(v)), span.1.min(u.max(v)));
            }
        }
        add(span.0, span.1);
    }
    found
}

/// A straight part of a stroke, with the box around it.
struct Band {
    from: Point,
    to: Point,
    radius: f64,
    bounds: Rect,
}

/// Cells looked at for one move. A longer move is compared with every band,
/// which is rare enough.
const MAX_CELLS: i64 = 16;
const MAX_BAND_CELLS: i64 = 4096;

/// The painted area, ready to be asked many times.
struct Area {
    bands: Vec<Band>,
    /// Bands near each square of the bed: a photo has millions of short moves.
    cells: HashMap<(i64, i64), Vec<usize>>,
    cell_mm: f64,
    /// Bands too long for the cells: always compared.
    long: Vec<usize>,
}

impl Area {
    fn new(strokes: &[Stroke]) -> Self {
        let bands: Vec<Band> = strokes
            .iter()
            .flat_map(|s| s.parts().map(|(a, b)| (a, b, s.radius_mm)))
            .map(|(from, to, radius)| Band {
                from,
                to,
                radius,
                bounds: Rect::from_points(from, to).inflate(radius, radius),
            })
            .collect();
        let widest = bands.iter().map(|b| b.radius).fold(0.0, f64::max);
        let mut area = Self {
            bands,
            cells: HashMap::new(),
            cell_mm: widest.max(1.0),
            long: Vec::new(),
        };
        for (i, band) in area.bands.iter().enumerate() {
            if area.count(band.bounds) > MAX_BAND_CELLS {
                area.long.push(i);
                continue;
            }
            for cell in area.around(band.bounds) {
                area.cells.entry(cell).or_default().push(i);
            }
        }
        area
    }

    fn cell(&self, v: f64) -> i64 {
        // The bed is a few metres at most; anything else saturates.
        (v / self.cell_mm).floor() as i64
    }

    fn count(&self, r: Rect) -> i64 {
        let wide = self.cell(r.x1).saturating_sub(self.cell(r.x0));
        let high = self.cell(r.y1).saturating_sub(self.cell(r.y0));
        wide.saturating_add(1)
            .saturating_mul(high.saturating_add(1))
    }

    fn around(&self, r: Rect) -> impl Iterator<Item = (i64, i64)> + use<> {
        let (x0, x1) = (self.cell(r.x0), self.cell(r.x1));
        let (y0, y1) = (self.cell(r.y0), self.cell(r.y1));
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    }

    /// Painted parts of a segment, in order and merged.
    fn spans(&self, from: Point, to: Point, out: &mut Vec<(f64, f64)>) {
        out.clear();
        let own = Rect::from_points(from, to);
        let mut add = |band: &Band| {
            let b = band.bounds;
            let apart = own.x1 < b.x0 || own.x0 > b.x1 || own.y1 < b.y0 || own.y0 > b.y1;
            if !apart {
                out.extend(inside(from, to, band.from, band.to, band.radius));
            }
        };
        if self.count(own) <= MAX_CELLS {
            // A band met in two cells gives the same part twice, merged below.
            let near = self.around(own).filter_map(|c| self.cells.get(&c));
            near.flatten()
                .chain(&self.long)
                .for_each(|i| add(&self.bands[*i]));
        } else {
            self.bands.iter().for_each(add);
        }
        if out.len() < 2 {
            return;
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut kept = 0;
        for i in 1..out.len() {
            if out[i].0 <= out[kept].1 + 1e-9 {
                out[kept].1 = out[kept].1.max(out[i].1);
            } else {
                kept += 1;
                out[kept] = out[i];
            }
        }
        out.truncate(kept + 1);
    }

    fn contains(&self, p: Point) -> bool {
        self.bands
            .iter()
            .any(|b| distance(p, b.from, b.to) <= b.radius)
    }
}

/// Keeps the painted parts of a job, in the same order and with the same power
/// and speed.
pub(crate) fn keep_painted(
    toolpath: &mut Toolpath,
    touch: &TouchUp,
    project: &Project,
    start: Point,
) -> Result<(), CamError> {
    let area = Area::new(&touch.strokes);
    let blocks = std::mem::take(&mut toolpath.blocks);
    let mut at = start;
    let mut spans = Vec::new();
    let mut count = 0;
    for block in blocks {
        let Some(layer) = project.layer(block.layer) else {
            continue;
        };
        if touch.cuts_only && layer.mode != CutMode::Line {
            continue;
        }
        let mut builder = Builder::new(layer, at, MAX_MOVES.saturating_sub(count));
        for m in &block.moves {
            match m {
                Move::Rapid(_) => {}
                Move::Cut(c) => {
                    area.spans(c.from, c.to, &mut spans);
                    for (low, high) in &spans {
                        builder.rapid(c.from.lerp(c.to, *low))?;
                        builder.cut(c.from.lerp(c.to, *high), f64::from(c.power_pct))?;
                    }
                }
                Move::Dwell(d) => {
                    if area.contains(d.at) {
                        builder.rapid(d.at)?;
                        builder.dwell(f64::from(d.power_pct), f64::from(d.seconds) * 1000.0)?;
                    }
                }
            }
        }
        if builder.moves.iter().any(Move::is_burning) {
            at = builder.at;
            count += builder.moves.len();
            toolpath.blocks.push(Block {
                moves: builder.moves,
                ..block
            });
        }
    }
    if toolpath.blocks.is_empty() {
        return Err(CamError::NothingPainted);
    }
    Ok(())
}

/// Passes to do: the ones of the layer, or the ones the user asks for.
pub(crate) fn passes(layer_passes: u32, touch: Option<&TouchUp>) -> u32 {
    touch
        .and_then(|t| t.passes)
        .map_or(layer_passes, |n| n.clamp(1, 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_painted_part_of_a_line_is_exact() {
        let p = Point::new;
        // A dot of 2 mm on a line of 20 mm.
        let dot = inside(p(0.0, 0.0), p(20.0, 0.0), p(10.0, 0.0), p(10.0, 0.0), 2.0);
        let (a, b) = dot.unwrap();
        assert!((a - 0.4).abs() < 1e-9 && (b - 0.6).abs() < 1e-9);
        // A stroke along the line, then one across it.
        let along = inside(p(0.0, 1.0), p(20.0, 1.0), p(5.0, 0.0), p(15.0, 0.0), 1.5).unwrap();
        let reach = (1.5_f64 * 1.5 - 1.0).sqrt();
        assert!((along.0 * 20.0 - (5.0 - reach)).abs() < 1e-9);
        assert!((along.1 * 20.0 - (15.0 + reach)).abs() < 1e-9);
        let across = inside(p(0.0, 0.0), p(20.0, 0.0), p(8.0, -9.0), p(8.0, 9.0), 1.0).unwrap();
        assert!((across.0 - 0.35).abs() < 1e-9 && (across.1 - 0.45).abs() < 1e-9);
        assert_eq!(
            inside(p(0.0, 5.0), p(20.0, 5.0), p(0.0, 0.0), p(20.0, 0.0), 2.0),
            None
        );
    }

    #[test]
    fn sampling_agrees_with_the_spans() {
        let p = Point::new;
        let strokes = [
            Stroke {
                points: vec![p(3.0, 2.0), p(9.0, 7.0), p(4.0, 12.0)],
                radius_mm: 1.7,
            },
            Stroke::new(p(12.0, 5.0), 2.5),
            // Far too long for the cells.
            Stroke {
                points: vec![p(-1e7, 9.0), p(1e7, 9.5)],
                radius_mm: 0.4,
            },
        ];
        let area = Area::new(&strokes);
        let mut spans = Vec::new();
        for i in 0..60 {
            let angle = f64::from(i) * 0.41;
            let from = p(7.0, 6.0) + Vec2::from_angle(angle) * 11.0;
            let to = p(7.0, 6.0) - Vec2::from_angle(angle + 0.3) * 11.0;
            area.spans(from, to, &mut spans);
            for k in 0..500 {
                let t = f64::from(k) / 500.0;
                let edge = spans
                    .iter()
                    .any(|s| (s.0 - t).abs() < 1e-3 || (s.1 - t).abs() < 1e-3);
                let painted = spans.iter().any(|s| s.0 <= t && t <= s.1);
                assert!(
                    edge || painted == area.contains(from.lerp(to, t)),
                    "{i} {t}"
                );
            }
        }
    }
}
