//! Rows of slits that let a stiff sheet bend.
//!
//! Each strip of wood between two rows twists a little. It can turn until its
//! corner fills the slit, so the width of the slit, the thickness of the sheet
//! and the number of rows give the tightest bend.

use crate::geom::Polyline;
use crate::{LayerId, NewShape};
use kurbo::{BezPath, Point};

/// Rows beyond this would take hours, and are almost surely a mistake.
const MAX_SLITS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HingeStyle {
    #[default]
    Straight,
    /// The same slits, waving side to side.
    Wave,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HingeOptions {
    /// Size of the sheet along the slits.
    pub width_mm: f64,
    pub thickness_mm: f64,
    /// 90 for a corner, 180 for a U.
    pub angle_deg: f64,
    /// Radius inside the bend.
    pub radius_mm: f64,
    /// Width of the burnt line.
    pub kerf_mm: f64,
    /// Wood left between two rows. `None`: from the thickness.
    pub strip_mm: Option<f64>,
    /// Length of a slit. `None`: from the thickness.
    pub slit_mm: Option<f64>,
    pub style: HingeStyle,
    /// The slits go from left to right instead of bottom to top.
    pub flat: bool,
}

impl Default for HingeOptions {
    fn default() -> Self {
        Self {
            width_mm: 80.0,
            thickness_mm: 3.0,
            angle_deg: 90.0,
            radius_mm: 35.0,
            kerf_mm: 0.15,
            strip_mm: None,
            slit_mm: None,
            style: HingeStyle::Straight,
            flat: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HingeError {
    #[error("{0} is not a valid value")]
    BadValue(&'static str),
    #[error("the sheet is too narrow for these slits")]
    TooNarrow,
    #[error("there are too many slits")]
    TooMany,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hinge {
    /// Slits centered on zero.
    pub path: BezPath,
    /// Size of the part that bends, across the slits.
    pub length_mm: f64,
    pub rows: u32,
    pub slits: usize,
    /// Tightest radius that these slits allow for the angle.
    pub min_radius_mm: f64,
    /// Length of all the slits.
    pub cut_mm: f64,
}

impl HingeOptions {
    pub fn strip(&self) -> f64 {
        self.strip_mm
            .unwrap_or_else(|| (self.thickness_mm * 0.5).clamp(1.0, 5.0))
    }

    pub fn slit(&self) -> f64 {
        self.slit_mm
            .unwrap_or_else(|| (self.thickness_mm * 10.0).clamp(15.0, 60.0))
    }

    /// Wood left between two slits of a row.
    fn bridge(&self) -> f64 {
        self.thickness_mm.clamp(2.0, 6.0)
    }

    /// Length of the bent part, in the middle of the sheet.
    pub fn length(&self) -> f64 {
        self.angle_deg.to_radians() * (self.radius_mm + self.thickness_mm / 2.0)
    }

    fn check(&self) -> Result<(), HingeError> {
        for (name, v, low, high) in [
            ("width", self.width_mm, 1.0, 5000.0),
            ("thickness", self.thickness_mm, 0.1, 50.0),
            ("angle", self.angle_deg, 1.0, 360.0),
            ("radius", self.radius_mm, 0.0, 5000.0),
            ("kerf", self.kerf_mm, 0.01, 5.0),
            ("strip", self.strip(), 0.2, 100.0),
            ("slit", self.slit(), 1.0, 5000.0),
        ] {
            if !(low..=high).contains(&v) {
                return Err(HingeError::BadValue(name));
            }
        }
        Ok(())
    }
}

/// Start and end of the slits of a row, from 0 to the width of the sheet.
fn row(width: f64, count: usize, bridge: f64, shifted: bool) -> Vec<(f64, f64)> {
    let slit = (width - (count as f64 + 1.0) * bridge) / count as f64;
    let period = slit + bridge;
    if !shifted {
        return (0..count)
            .map(|i| bridge + i as f64 * period)
            .map(|start| (start, start + slit))
            .collect();
    }
    // Open on both sides, with the bridges in the middle of the slits of the
    // other rows.
    let bridges = (0..count).map(|i| bridge + i as f64 * period + (slit - bridge) / 2.0);
    let mut out = Vec::with_capacity(count + 1);
    let mut from = 0.0;
    for start in bridges {
        out.push((from, start));
        from = start + bridge;
    }
    out.push((from, width));
    out
}

pub fn hinge(o: &HingeOptions) -> Result<Hinge, HingeError> {
    o.check()?;
    let (width, bridge, strip) = (o.width_mm, o.bridge(), o.strip());
    if width < 3.0 * bridge + 2.0 {
        return Err(HingeError::TooNarrow);
    }
    // In range: every size is limited above.
    let count = ((width - bridge) / (o.slit() + bridge)).round().max(1.0) as usize;
    let length = o.length();
    let gaps = (length / (strip + o.kerf_mm)).round().max(2.0);
    if gaps * (count as f64 + 1.0) > MAX_SLITS as f64 {
        return Err(HingeError::TooMany);
    }
    let rows = gaps as u32 + 1;
    let pitch = length / gaps;
    let period = (width - bridge) / count as f64;
    let wave = match o.style {
        HingeStyle::Straight => 0.0,
        HingeStyle::Wave => (period * 0.08).min(4.0),
    };
    // Every row bends the same way, so the strips keep their width.
    let sway = |along: f64| wave * (std::f64::consts::TAU * along / period).sin();
    let mut path = BezPath::new();
    let (mut slits, mut cut) = (0, 0.0);
    for i in 0..rows {
        let across = f64::from(i) * pitch - length / 2.0;
        for (mut start, mut end) in row(width, count, bridge, i % 2 == 1) {
            if start == 0.0 {
                // From the inside to the edge: such slits are cut before the
                // outline of the sheet, like the others.
                std::mem::swap(&mut start, &mut end);
            }
            let steps = if wave > 0.0 {
                ((end - start).abs() / period * 32.0)
                    .ceil()
                    .clamp(1.0, 500.0) as u32
            } else {
                1
            };
            let points = (0..=steps)
                .map(|k| start + (end - start) * f64::from(k) / f64::from(steps))
                .map(|along| {
                    let (x, y) = (across + sway(along), along - width / 2.0);
                    if o.flat {
                        Point::new(y, x)
                    } else {
                        Point::new(x, y)
                    }
                })
                .collect();
            let line = Polyline {
                points,
                closed: false,
            };
            cut += line.length();
            slits += 1;
            path.extend(line.to_bezpath().iter());
        }
    }
    // Between the rows are the strips that turn.
    let turn = o.kerf_mm / o.thickness_mm;
    let needed = o.angle_deg.to_radians() / turn;
    let min_length = needed * (strip + o.kerf_mm);
    let min_radius = min_length / o.angle_deg.to_radians() - o.thickness_mm / 2.0;
    Ok(Hinge {
        path,
        length_mm: length,
        rows,
        slits,
        min_radius_mm: min_radius.max(0.0),
        cut_mm: cut,
    })
}

impl Hinge {
    pub fn shape(&self, layer: LayerId, center: Point) -> NewShape {
        NewShape::path(layer, self.path.clone()).at(center.x, center.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::flatten;

    fn lines(o: &HingeOptions) -> Vec<Polyline> {
        flatten(&hinge(o).unwrap().path, 0.01)
    }

    #[test]
    fn slits_stay_on_the_sheet_and_leave_bridges() {
        for style in [HingeStyle::Straight, HingeStyle::Wave] {
            for width_mm in [15.0, 80.0, 300.0] {
                let o = HingeOptions {
                    width_mm,
                    style,
                    ..HingeOptions::default()
                };
                let h = hinge(&o).unwrap();
                let lines = lines(&o);
                assert_eq!(lines.len(), h.slits);
                let half = width_mm / 2.0 + 1e-9;
                assert!(
                    lines
                        .iter()
                        .flat_map(|l| &l.points)
                        .all(|p| p.y.abs() <= half)
                );
                if style == HingeStyle::Wave {
                    continue;
                }
                // Along any row, some wood is left.
                let pitch = h.length_mm / f64::from(h.rows - 1);
                for i in 0..h.rows {
                    let x = f64::from(i) * pitch - h.length_mm / 2.0;
                    let cut: f64 = lines
                        .iter()
                        .filter(|l| (l.points[0].x - x).abs() < 1e-6)
                        .map(Polyline::length)
                        .sum();
                    assert!(cut < width_mm - 1.9, "{cut} of {width_mm}");
                }
            }
        }
    }

    #[test]
    fn no_straight_way_through_the_wood_across_the_slits() {
        // The strips can only twist if every way across meets a slit.
        let o = HingeOptions::default();
        let h = hinge(&o).unwrap();
        let lines = lines(&o);
        for i in 0..=200 {
            let y = (f64::from(i) / 200.0 - 0.5) * o.width_mm * 0.999;
            let met = lines
                .iter()
                .filter(|l| {
                    let (a, b) = (l.points[0].y, l.points[1].y);
                    a.min(b) <= y && y <= a.max(b)
                })
                .count();
            assert!(met as u32 >= h.rows / 2 - 1, "{y}: {met} of {}", h.rows);
        }
    }

    #[test]
    fn the_bend_follows_the_geometry() {
        let o = HingeOptions {
            radius_mm: 30.0,
            ..HingeOptions::default()
        };
        let h = hinge(&o).unwrap();
        // A quarter turn of 31.5 mm radius.
        assert!((h.length_mm - 31.5 * std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        // 3 mm thick, 0.15 mm slits: 0.05 rad per strip, 1.65 mm each.
        assert!((h.min_radius_mm - (1.65 / 0.05 - 1.5)).abs() < 1e-9);
        let wider = hinge(&HingeOptions {
            kerf_mm: 0.3,
            ..o.clone()
        });
        assert!(wider.unwrap().min_radius_mm < h.min_radius_mm);
        let turned = HingeOptions { flat: true, ..o };
        let bounds = kurbo::Shape::bounding_box(&hinge(&turned).unwrap().path);
        assert!((bounds.width() - 80.0).abs() < 1e-9);
    }

    #[test]
    fn impossible_values_are_refused() {
        let with = |change: fn(&mut HingeOptions)| {
            let mut o = HingeOptions::default();
            change(&mut o);
            hinge(&o)
        };
        assert_eq!(with(|o| o.width_mm = 5.0), Err(HingeError::TooNarrow));
        assert_eq!(
            with(|o| o.radius_mm = f64::NAN),
            Err(HingeError::BadValue("radius"))
        );
        assert_eq!(
            with(|o| o.strip_mm = Some(0.0)),
            Err(HingeError::BadValue("strip"))
        );
        let huge = with(|o| (o.radius_mm, o.width_mm) = (5000.0, 5000.0));
        assert_eq!(huge, Err(HingeError::TooMany));
    }
}
