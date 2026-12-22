//! Boxes cut from flat sheets, held by finger joints.

use crate::geom::{FillRule, Polyline, Region, RegionOp};
use crate::{BedConfig, Command, LayerId, NewShape};
use kurbo::{BezPath, Point, Rect};

#[derive(Debug, Clone, PartialEq)]
pub struct BoxOptions {
    pub width_mm: f64,
    pub depth_mm: f64,
    pub height_mm: f64,
    pub thickness_mm: f64,
    /// Wanted width of the fingers. The real one divides the side evenly.
    pub finger_mm: f64,
    /// Added to the width of the fingers for a tighter fit.
    pub tightness_mm: f64,
    /// The sizes are those of the space inside.
    pub inside: bool,
    pub lid: bool,
}

impl Default for BoxOptions {
    fn default() -> Self {
        Self {
            width_mm: 100.0,
            depth_mm: 80.0,
            height_mm: 50.0,
            thickness_mm: 3.0,
            finger_mm: 10.0,
            tightness_mm: 0.0,
            inside: false,
            lid: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
    Left,
    Right,
    Bottom,
    Top,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub side: Side,
    pub width_mm: f64,
    pub height_mm: f64,
    /// Outline centered on zero.
    pub path: BezPath,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BoxError {
    #[error("{0} is not a valid value")]
    BadValue(&'static str),
    #[error("the box is too small for sheets this thick")]
    TooSmall,
}

/// Which parts of an edge a panel keeps.
#[derive(Clone, Copy, PartialEq)]
enum Edge {
    /// Nothing on the other side.
    Plain,
    /// The first and last fingers, corners included.
    First,
    /// The first and last fingers, corners left to the other panel.
    Between,
    /// The gaps left by the other panel.
    Second,
}

/// Fingers between the two corners: always odd, so that both ends match.
fn fingers(length: f64, thickness: f64, wanted: f64) -> Result<u32, BoxError> {
    let inner = length - 2.0 * thickness;
    if inner / 3.0 < 1.0 {
        return Err(BoxError::TooSmall);
    }
    // In range: lengths are limited to 5 m and fingers to 1 mm.
    let count = (inner / wanted).floor().clamp(3.0, 5000.0) as u32;
    Ok(if count.is_multiple_of(2) {
        count - 1
    } else {
        count
    })
}

/// The front and back own the corners. The bottom and top fill the gaps left
/// by the four walls.
pub fn panels(o: &BoxOptions) -> Result<Vec<Panel>, BoxError> {
    let check = |name, v: f64, low: f64, high: f64| {
        if (low..=high).contains(&v) {
            Ok(())
        } else {
            Err(BoxError::BadValue(name))
        }
    };
    check("width", o.width_mm, 1.0, 5000.0)?;
    check("depth", o.depth_mm, 1.0, 5000.0)?;
    check("height", o.height_mm, 1.0, 5000.0)?;
    check("thickness", o.thickness_mm, 0.1, 100.0)?;
    check("finger", o.finger_mm, 1.0, 1000.0)?;
    check("tightness", o.tightness_mm, -1.0, 1.0)?;
    let t = o.thickness_mm;
    let (mut w, mut d, mut h) = (o.width_mm, o.depth_mm, o.height_mm);
    if o.inside {
        w += 2.0 * t;
        d += 2.0 * t;
        h += if o.lid { 2.0 * t } else { t };
    }
    let top = |edge| if o.lid { edge } else { Edge::Plain };
    // Edges go: bottom, right, top, left.
    let front = [Edge::First, Edge::First, top(Edge::First), Edge::First];
    let wall = [
        Edge::Between,
        Edge::Second,
        // Without a lid, the wall still leaves the corners to the front.
        top(Edge::Between),
        Edge::Second,
    ];
    let flat = [Edge::Second; 4];
    let mut list = vec![
        (Side::Front, w, h, front),
        (Side::Back, w, h, front),
        (Side::Left, d, h, wall),
        (Side::Right, d, h, wall),
        (Side::Bottom, w, d, flat),
    ];
    if o.lid {
        list.push((Side::Top, w, d, flat));
    }
    list.into_iter()
        .map(|(side, width, height, edges)| {
            Ok(Panel {
                side,
                width_mm: width,
                height_mm: height,
                path: panel(width, height, edges, o)?,
            })
        })
        .collect()
}

fn rect(r: Rect) -> Polyline {
    Polyline::closed(vec![
        Point::new(r.x0, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, r.y1),
        Point::new(r.x0, r.y1),
    ])
}

fn panel(w: f64, h: f64, edges: [Edge; 4], o: &BoxOptions) -> Result<BezPath, BoxError> {
    let t = o.thickness_mm;
    let mut cuts = Vec::new();
    for (index, edge) in edges.into_iter().enumerate() {
        let across = index % 2 == 0;
        let length = if across { w } else { h };
        // Notches go a little out of the panel, so that no thread remains.
        let mut notch = |from: f64, to: f64| {
            let (x, y) = (w / 2.0, h / 2.0);
            let out = 1.0;
            cuts.push(rect(match index {
                0 => Rect::new(from - x, -y - out, to - x, t - y),
                1 => Rect::new(x - t, from - y, x + out, to - y),
                2 => Rect::new(from - x, y - t, to - x, y + out),
                _ => Rect::new(-x - out, from - y, t - x, to - y),
            }));
        };
        if edge == Edge::Plain {
            continue;
        }
        let count = fingers(length, t, o.finger_mm)?;
        let step = (length - 2.0 * t) / f64::from(count);
        if o.tightness_mm.abs() >= step / 2.0 {
            return Err(BoxError::BadValue("tightness"));
        }
        if matches!(edge, Edge::Between | Edge::Second) {
            notch(-1.0, t);
            notch(length - t, length + 1.0);
        }
        for i in 0..count {
            let keeps_odd = edge == Edge::Second;
            if (i % 2 == 1) == keeps_odd {
                continue;
            }
            // Both panels take a share of the tightness on both sides.
            let share = o.tightness_mm / 4.0;
            let low = t + f64::from(i) * step;
            let from = if i == 0 { low } else { low + share };
            let to = if i + 1 == count {
                low + step
            } else {
                low + step - share
            };
            notch(from, to);
        }
    }
    let full = Region::from_polylines(
        &[rect(Rect::from_center_size(Point::ZERO, (w, h)))],
        FillRule::NonZero,
    );
    let cuts = Region::from_polylines(&cuts, FillRule::NonZero);
    let result = full.combine(&cuts, RegionOp::Difference);
    // A panel in several pieces, or without a middle, cannot hold.
    if result.contours().count() != 1 {
        return Err(BoxError::TooSmall);
    }
    Ok(result.to_bezpath())
}

/// Panels in rows from the top left of the bed, ready to add.
pub fn lay_out(
    panels: &[Panel],
    bed: &BedConfig,
    layer: LayerId,
    name: impl Fn(Side) -> String,
) -> Command {
    const GAP: f64 = 5.0;
    let (mut x, mut top, mut row) = (GAP, bed.height_mm - GAP, 0.0_f64);
    let shapes = panels
        .iter()
        .map(|p| {
            if x > GAP && x + p.width_mm > bed.width_mm {
                (x, top, row) = (GAP, top - row - GAP, 0.0);
            }
            let mut shape = NewShape::path(layer, p.path.clone())
                .at(x + p.width_mm / 2.0, top - p.height_mm / 2.0);
            shape.name = name(p.side);
            x += p.width_mm + GAP;
            row = row.max(p.height_mm);
            shape
        })
        .collect();
    Command::AddShapes { shapes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::flatten;
    use kurbo::Shape;

    fn outline(panel: &Panel) -> Polyline {
        flatten(&panel.path, 0.001).remove(0)
    }

    /// Point of the box, in millimetres, to a point of a panel. `None` when
    /// it is not in the sheet.
    fn on_panel(side: Side, p: [f64; 3], size: [f64; 3], t: f64) -> Option<Point> {
        let [x, y, z] = p;
        let [w, d, h] = size;
        let (inside, u, v) = match side {
            Side::Front => (y < t, x - w / 2.0, z - h / 2.0),
            Side::Back => (y > d - t, x - w / 2.0, z - h / 2.0),
            Side::Left => (x < t, y - d / 2.0, z - h / 2.0),
            Side::Right => (x > w - t, y - d / 2.0, z - h / 2.0),
            Side::Bottom => (z < t, x - w / 2.0, y - d / 2.0),
            Side::Top => (z > h - t, x - w / 2.0, y - d / 2.0),
        };
        inside.then_some(Point::new(u, v))
    }

    /// Puts the box together: each bit of wall belongs to one panel only.
    fn assemble(o: &BoxOptions, size: [f64; 3]) {
        let list: Vec<(Side, Polyline)> = panels(o)
            .unwrap()
            .iter()
            .map(|p| (p.side, outline(p)))
            .collect();
        let t = o.thickness_mm;
        let steps = |length: f64| {
            (0..)
                .map(|i| 0.37 + f64::from(i) * 0.93)
                .take_while(move |v| *v < length)
        };
        let mut checked = 0;
        for x in steps(size[0]) {
            for y in steps(size[1]) {
                for z in steps(size[2]) {
                    let p = [x, y, z];
                    let sheets = list
                        .iter()
                        .filter_map(|(side, line)| Some((line, on_panel(*side, p, size, t)?)));
                    let (mut near, mut owners) = (0, 0);
                    for (line, at) in sheets {
                        near += 1;
                        owners += u32::from(line.contains(at));
                    }
                    assert_eq!(owners, u32::from(near > 0), "{p:?}");
                    checked += near;
                }
            }
        }
        assert!(checked > 1000);
    }

    #[test]
    fn panels_fill_the_walls_without_overlap() {
        let mut o = BoxOptions {
            width_mm: 41.0,
            depth_mm: 32.0,
            height_mm: 23.0,
            finger_mm: 5.0,
            ..BoxOptions::default()
        };
        assemble(&o, [41.0, 32.0, 23.0]);
        o.lid = false;
        assemble(&o, [41.0, 32.0, 23.0]);
        o.inside = true;
        assemble(&o, [47.0, 38.0, 26.0]);
        o.lid = true;
        o.finger_mm = 500.0;
        assemble(&o, [47.0, 38.0, 29.0]);
    }

    #[test]
    fn panels_have_the_outer_size() {
        let list = panels(&BoxOptions::default()).unwrap();
        assert_eq!(list.len(), 6);
        for p in &list {
            let b = p.path.bounding_box();
            assert!((b.width() - p.width_mm).abs() < 1e-3, "{:?}", p.side);
            assert!((b.height() - p.height_mm).abs() < 1e-3, "{:?}", p.side);
        }
    }

    #[test]
    fn tightness_widens_the_fingers() {
        let volume = |tightness_mm| {
            let o = BoxOptions {
                tightness_mm,
                ..BoxOptions::default()
            };
            let list = panels(&o).unwrap();
            list.iter().map(|p| outline(p).signed_area()).sum::<f64>()
        };
        assert!(volume(0.2) > volume(0.0) + 1.0 && volume(0.0) > volume(-0.2) + 1.0);
    }

    #[test]
    fn impossible_boxes_are_refused() {
        let with = |change: fn(&mut BoxOptions)| {
            let mut o = BoxOptions::default();
            change(&mut o);
            panels(&o)
        };
        assert_eq!(with(|o| o.height_mm = 7.0), Err(BoxError::TooSmall));
        assert_eq!(with(|o| o.thickness_mm = 45.0), Err(BoxError::TooSmall));
        assert!(with(|o| o.width_mm = f64::NAN).is_err());
        assert!(with(|o| o.finger_mm = 0.0).is_err());
        assert!(with(|o| (o.finger_mm, o.tightness_mm) = (1.0, 1.0)).is_err());
    }
}
