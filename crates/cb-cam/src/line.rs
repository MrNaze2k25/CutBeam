//! `Line` mode: following outlines, with kerf, tabs and cutting order.

use crate::CamError;
use crate::options::JobOptions;
use crate::toolpath::Builder;
use cb_core::CutLayer;
use cb_core::geom::{FillRule, Join, Polyline, Region};
use cb_core::kurbo::{Point, Rect, Vec2};
use cb_core::shape::Leaf;

/// Above this count, the order is left as drawn to keep the wait short.
const MAX_SORTED: usize = 6000;

pub(crate) struct Contour {
    line: Polyline,
    /// Middle of each tab, as a distance along the line.
    tabs: Vec<f64>,
    bounds: Rect,
    /// Number of contours around this one.
    depth: usize,
}

/// Flattened outlines with the kerf applied. Outer contours grow and holes
/// shrink by half the beam width, so parts come out at their drawn size.
pub(crate) fn prepare(lines: &[(Vec<Polyline>, &Leaf<'_>)], layer: &CutLayer) -> Vec<Contour> {
    let mut contours: Vec<Contour> = Vec::new();
    for (polylines, leaf) in lines {
        let tabs: Vec<Point> = leaf.tab_points().collect();
        for line in polylines {
            contours.push(Contour {
                tabs: tab_positions(line, &tabs, 0.05),
                bounds: bounds(line),
                line: line.clone(),
                depth: 0,
            });
        }
    }
    nest(&mut contours);
    if layer.kerf_mm > 0.0 {
        contours = contours
            .into_iter()
            .flat_map(|c| shift(c, layer.kerf_mm / 2.0))
            .collect();
    }
    contours
}

fn bounds(line: &Polyline) -> Rect {
    let start = line.points.first().copied().unwrap_or_default();
    line.points
        .iter()
        .fold(Rect::from_points(start, start), |r, p| r.union_pt(*p))
}

/// Tabs that lie on this line. A shape can have several contours, and each tab
/// belongs to the one it was placed on.
fn tab_positions(line: &Polyline, tabs: &[Point], reach: f64) -> Vec<f64> {
    let mut found: Vec<f64> = tabs
        .iter()
        .filter_map(|t| line.nearest(*t))
        .filter(|(distance, _)| *distance <= reach)
        .map(|(_, along)| along)
        .collect();
    found.sort_by(f64::total_cmp);
    found
}

fn nest(contours: &mut [Contour]) {
    if contours.len() > MAX_SORTED {
        return;
    }
    let depths: Vec<usize> = contours
        .iter()
        .enumerate()
        .map(|(i, inner)| {
            let Some(p) = inner.line.points.first() else {
                return 0;
            };
            contours
                .iter()
                .enumerate()
                .filter(|(j, outer)| {
                    *j != i
                        && outer.line.closed
                        && outer.bounds.contains(*p)
                        && outer.bounds.area() > inner.bounds.area()
                        && outer.line.contains(*p)
                })
                .count()
        })
        .collect();
    for (contour, depth) in contours.iter_mut().zip(depths) {
        contour.depth = depth;
    }
}

fn shift(contour: Contour, distance: f64) -> Vec<Contour> {
    if !contour.line.closed {
        return vec![contour];
    }
    let outwards = contour.depth.is_multiple_of(2);
    let region = Region::from_polylines(std::slice::from_ref(&contour.line), FillRule::EvenOdd)
        .offset(if outwards { distance } else { -distance }, Join::Round);
    let tabs: Vec<Point> = contour
        .tabs
        .iter()
        .filter_map(|along| point_at(&contour.line, *along))
        .collect();
    region
        .contours()
        .map(|line| Contour {
            tabs: tab_positions(&line, &tabs, distance * 1.5 + 0.05),
            bounds: bounds(&line),
            line,
            depth: contour.depth,
        })
        .collect()
}

fn point_at(line: &Polyline, along: f64) -> Option<Point> {
    let mut left = along;
    let mut last = line.points.first().copied();
    for (a, b) in line.segments() {
        let length = a.distance(b);
        if left <= length && length > 0.0 {
            return Some(a.lerp(b, left / length));
        }
        left -= length;
        last = Some(b);
    }
    last
}

/// Cuts inner contours before the ones around them, otherwise the nearest one
/// first.
pub(crate) fn cut(
    builder: &mut Builder,
    contours: &[Contour],
    layer: &CutLayer,
    options: &JobOptions,
) -> Result<(), CamError> {
    let sorted = options.shortest_path && contours.len() <= MAX_SORTED;
    let mut waiting: Vec<&Contour> = contours.iter().collect();
    if options.inner_first {
        waiting.sort_by_key(|c| std::cmp::Reverse(c.depth));
    }
    // Contours that still have something uncut inside them.
    while !waiting.is_empty() {
        let index = if sorted {
            nearest(&waiting, builder.at, options.inner_first)
        } else {
            0
        };
        let contour = waiting.remove(index);
        follow(builder, contour, layer)?;
    }
    Ok(())
}

fn nearest(waiting: &[&Contour], at: Point, inner_first: bool) -> usize {
    let distance = |c: &Contour| {
        let line = &c.line;
        let ends = [line.points.first(), line.points.last()];
        let points: Box<dyn Iterator<Item = &Point>> = if line.closed {
            Box::new(line.points.iter())
        } else {
            Box::new(ends.into_iter().flatten())
        };
        points
            .map(|p| p.distance_squared(at))
            .fold(f64::INFINITY, f64::min)
    };
    let blocked = |c: &Contour| {
        waiting.iter().any(|inner| {
            inner.depth > c.depth
                && c.line.closed
                && inner
                    .line
                    .points
                    .first()
                    .is_some_and(|p| c.bounds.contains(*p) && c.line.contains(*p))
        })
    };
    let mut order: Vec<(f64, usize)> = waiting
        .iter()
        .enumerate()
        .map(|(i, c)| (distance(c), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    order
        .into_iter()
        .map(|(_, i)| i)
        .find(|i| !inner_first || !blocked(waiting[*i]))
        .unwrap_or(0)
}

fn follow(builder: &mut Builder, contour: &Contour, layer: &CutLayer) -> Result<(), CamError> {
    let line = &contour.line;
    let gaps = gaps(contour, layer);
    if gaps.is_empty() {
        let mut points = start_near(line, builder.at);
        if line.closed {
            overcut(&mut points, layer.overcut_mm);
            if let Some(start) = lead_in(contour, &points, layer.lead_in_mm) {
                points.insert(0, start);
            }
        }
        return burn(builder, &points, layer, true);
    }
    for (i, piece) in pieces(line, &gaps).iter().enumerate() {
        burn(builder, piece, layer, i == 0)?;
    }
    Ok(())
}

fn burn(
    builder: &mut Builder,
    points: &[Point],
    layer: &CutLayer,
    pierce: bool,
) -> Result<(), CamError> {
    let Some((first, others)) = points.split_first() else {
        return Ok(());
    };
    builder.rapid(*first)?;
    if pierce && layer.pierce_ms > 0.0 {
        builder.dwell(layer.max_power_pct, layer.pierce_ms)?;
    }
    for p in others {
        builder.cut(*p, layer.max_power_pct)?;
    }
    Ok(())
}

/// Repeats the beginning of a loop, for `length`.
fn overcut(points: &mut Vec<Point>, length: f64) {
    let mut left = length;
    let start = points.clone();
    for pair in start.windows(2) {
        let edge = pair[0].distance(pair[1]);
        if left <= 0.0 || edge <= 0.0 {
            break;
        }
        points.push(pair[0].lerp(pair[1], (left / edge).min(1.0)));
        left -= edge;
    }
}

/// Point in the waste, in front of the start of a loop. Closer when there is
/// no room, as in a small hole.
fn lead_in(contour: &Contour, points: &[Point], length: f64) -> Option<Point> {
    let line = &contour.line;
    let count = line.points.len();
    if length <= 0.0 || count < 3 {
        return None;
    }
    let (start, next, last) = (points[0], points[1], points[count - 1]);
    // To the right of the travel: outside of a contour that turns left.
    let right = |v: Vec2| Vec2::new(v.y, -v.x) / v.hypot().max(1e-9);
    let mut away = right(start - last) + right(next - start);
    if away.hypot() < 0.1 {
        away = right(next - start);
    }
    // The waste is around the part, but inside its holes.
    let hole = !contour.depth.is_multiple_of(2);
    if (line.signed_area() < 0.0) != hole {
        away = -away;
    }
    let away = away / away.hypot().max(1e-9);
    (0..6)
        .map(|i| start + away * length / f64::from(1 << i))
        .find(|p| line.contains(*p) == hole)
}

/// Points in travel order: a loop starts at its nearest corner, an open line at
/// its nearest end.
fn start_near(line: &Polyline, at: Point) -> Vec<Point> {
    let mut points = line.points.clone();
    if line.closed {
        let start = points
            .iter()
            .enumerate()
            .min_by(|a, b| {
                a.1.distance_squared(at)
                    .total_cmp(&b.1.distance_squared(at))
            })
            .map_or(0, |(i, _)| i);
        points.rotate_left(start);
        points.extend(points.first().copied());
    } else if let (Some(first), Some(last)) = (points.first(), points.last())
        && last.distance_squared(at) < first.distance_squared(at)
    {
        points.reverse();
    }
    points
}

/// Uncut stretches, sorted and merged. The beam eats half a kerf on each side,
/// so the gap is wider than the tab.
fn gaps(contour: &Contour, layer: &CutLayer) -> Vec<(f64, f64)> {
    let half = (layer.tab_width_mm + layer.kerf_mm) / 2.0;
    let length = contour.line.length();
    let mut raw = dashes(length, layer);
    if contour.tabs.is_empty() || layer.tab_width_mm <= 0.0 {
        return raw;
    }
    if half * 2.0 * contour.tabs.len() as f64 >= length {
        // The tabs would leave nothing to cut.
        return vec![(0.0, length)];
    }
    for t in &contour.tabs {
        let (a, b) = (t - half, t + half);
        if a < 0.0 && contour.line.closed {
            raw.push((length + a, length));
        }
        if b > length && contour.line.closed {
            raw.push((0.0, b - length));
        }
        raw.push((a.max(0.0), b.min(length)));
    }
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for gap in raw {
        match merged.last_mut() {
            Some(last) if gap.0 <= last.1 => last.1 = last.1.max(gap.1),
            _ => merged.push(gap),
        }
    }
    merged
}

/// Skipped parts of a perforated line. The dashes are stretched a little, so
/// that a loop ends on a full one.
fn dashes(length: f64, layer: &CutLayer) -> Vec<(f64, f64)> {
    let period = layer.dash_mm + layer.skip_mm;
    if !layer.perforated || period <= 0.0 || length < period {
        return Vec::new();
    }
    let count = (length / period).round().max(1.0);
    let period = length / count;
    let dash = period * layer.dash_mm / (layer.dash_mm + layer.skip_mm);
    (0..count as usize)
        .map(|i| i as f64 * period)
        .map(|start| (start + dash, start + period))
        .collect()
}

/// Parts of the line between the gaps.
fn pieces(line: &Polyline, gaps: &[(f64, f64)]) -> Vec<Vec<Point>> {
    let length = line.length();
    let mut spans = Vec::new();
    let mut from = 0.0;
    for gap in gaps {
        spans.push((from, gap.0));
        from = gap.1;
    }
    spans.push((from, length));
    spans.retain(|s| s.1 - s.0 > 1e-6);
    let mut out: Vec<Vec<Point>> = spans
        .iter()
        .map(|(a, b)| {
            let mut points = Vec::new();
            let mut walked = 0.0;
            for (p, q) in line.segments() {
                let len = p.distance(q);
                let (start, end) = (walked, walked + len);
                walked = end;
                if end <= *a || start >= *b || len <= 0.0 {
                    continue;
                }
                if points.is_empty() {
                    points.push(p.lerp(q, ((a - start) / len).clamp(0.0, 1.0)));
                }
                points.push(p.lerp(q, ((b - start) / len).clamp(0.0, 1.0)));
            }
            points
        })
        .filter(|p| p.len() > 1)
        .collect();
    // The two ends of a loop belong together.
    let joins = spans.first().is_some_and(|s| s.0 == 0.0)
        && spans.last().is_some_and(|s| s.1 == length)
        && out.len() > 1;
    if line.closed
        && joins
        && let Some(mut last) = out.pop()
    {
        let first = out.remove(0);
        last.extend(first.into_iter().skip(1));
        out.insert(0, last);
    }
    out
}
