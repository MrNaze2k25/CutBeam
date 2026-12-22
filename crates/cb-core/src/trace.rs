//! Outlines of the dark areas of a picture.
//!
//! The border between dark and light is followed between the pixels, then
//! reduced to a few points and rounded where the drawing is not a corner.

use crate::geom::Polyline;
use crate::image::ImageData;
use kurbo::{BezPath, Point, Vec2};
use std::collections::HashMap;

/// Points of one drawing. A photo passes this limit, a logo stays far below.
const MAX_POINTS: usize = 3_000_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceOptions {
    /// Grey levels up to this one are dark.
    pub threshold: u8,
    /// From 0 (follows every pixel) to 1 (wide curves).
    pub smoothing: f64,
    /// Spots smaller than this, in pixels, are ignored.
    pub speckle_px: f64,
}

impl Default for TraceOptions {
    fn default() -> Self {
        Self {
            threshold: 127,
            smoothing: 0.4,
            speckle_px: 10.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TraceError {
    #[error("no outline was found: change the threshold")]
    Nothing,
    #[error("the picture has too many details to trace: raise the threshold or simplify it")]
    TooComplex,
}

/// Threshold that best separates the dark and light pixels (Otsu's method).
pub fn best_threshold(image: &ImageData) -> u8 {
    let mut counts = [0_u64; 256];
    for gray in image.adjusted_pixels() {
        counts[usize::from(gray)] += 1;
    }
    let total: u64 = counts.iter().sum();
    let sum: f64 = (0..)
        .zip(&counts)
        .map(|(g, n)| f64::from(g) * *n as f64)
        .sum();
    let (mut dark, mut dark_sum) = (0_u64, 0.0);
    // The first and last of equally good levels, to stop half way.
    let (mut best, mut first, mut last) = (-1.0, 127_u32, 127_u32);
    for (level, count) in (0_u32..).zip(&counts) {
        dark += count;
        dark_sum += f64::from(level) * *count as f64;
        let light = total - dark;
        if dark == 0 || light == 0 {
            continue;
        }
        let gap = dark_sum / dark as f64 - (sum - dark_sum) / light as f64;
        let score = dark as f64 * light as f64 * gap * gap;
        if score > best * (1.0 + 1e-12) {
            (best, first, last) = (score, level, level);
        } else if score >= best * (1.0 - 1e-12) {
            last = level;
        }
    }
    u8::try_from((first + last) / 2).unwrap_or(127)
}

/// Closed outlines in the picture's own coordinates: millimetres from its
/// center, Y up. Holes are contours inside others.
pub fn trace(image: &ImageData, options: &TraceOptions) -> Result<BezPath, TraceError> {
    let smoothing = if options.smoothing.is_finite() {
        options.smoothing.clamp(0.0, 1.0)
    } else {
        TraceOptions::default().smoothing
    };
    let tolerance = 0.3 + 2.0 * smoothing * smoothing;
    // Turns sharper than this stay corners.
    let corner = (35.0 + 40.0 * smoothing).to_radians();
    let scale = (
        image.width_mm / f64::from(image.width_px),
        image.height_mm / f64::from(image.height_px),
    );
    let place = |p: Point| {
        Point::new(
            p.x * scale.0 - image.width_mm / 2.0,
            image.height_mm / 2.0 - p.y * scale.1,
        )
    };
    let mut path = BezPath::new();
    for contour in contours(image, options.threshold)? {
        let contour = if smoothing > 0.0 {
            soften(&contour)
        } else {
            contour
        };
        let line = Polyline::closed(contour);
        if line.signed_area().abs() < options.speckle_px.max(0.0) {
            continue;
        }
        let kept = simplify(&line.points, tolerance);
        let kept = sharpen(&line.points, &kept, corner);
        if kept.len() >= 3 {
            round(&mut path, &kept, corner, tolerance, place);
        }
    }
    if path.elements().is_empty() {
        return Err(TraceError::Nothing);
    }
    Ok(path)
}

/// Border of the dark pixels, in pixels from the top left corner. Everything
/// around the picture is light, so each border closes.
fn contours(image: &ImageData, threshold: u8) -> Result<Vec<Vec<Point>>, TraceError> {
    let (w, h) = (i64::from(image.width_px), i64::from(image.height_px));
    let pixels = image.adjusted_pixels();
    let gray = |x: i64, y: i64| {
        let inside = (0..w).contains(&x) && (0..h).contains(&y);
        let index = usize::try_from(y * w + x).ok().filter(|_| inside);
        index.and_then(|i| pixels.get(i)).copied().unwrap_or(255)
    };
    // Between two levels, so that no pixel is exactly on it. White never is
    // dark, or the border could stay open.
    let level = f64::from(threshold.min(254)) + 0.5;
    let dark = |v: u8| f64::from(v) < level;
    // Name of the edge between a pixel and its right (0) or lower (1) one.
    let edge = |x: i64, y: i64, down: i64| ((y + 1) * (w + 2) + x + 1) * 2 + down;

    let mut steps: Vec<(i64, i64)> = Vec::new();
    let mut points: HashMap<i64, Point> = HashMap::new();
    for y in -1..h {
        for x in -1..w {
            let v = [
                gray(x, y),
                gray(x + 1, y),
                gray(x + 1, y + 1),
                gray(x, y + 1),
            ];
            let d = v.map(dark);
            if d[0] == d[1] && d[1] == d[2] && d[2] == d[3] {
                continue;
            }
            // Sides of the cell, clockwise on the screen.
            let names = [
                edge(x, y, 0),
                edge(x + 1, y, 1),
                edge(x, y + 1, 0),
                edge(x, y, 1),
            ];
            let at = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
            let mut crossed = Vec::with_capacity(4);
            for side in 0..4 {
                let next = (side + 1) % 4;
                if d[side] == d[next] {
                    continue;
                }
                let (a, b) = (f64::from(v[side]), f64::from(v[next]));
                let t = (level - a) / (b - a);
                let p = Point::new(
                    x as f64 + 0.5 + at[side].0 + t * (at[next].0 - at[side].0),
                    y as f64 + 0.5 + at[side].1 + t * (at[next].1 - at[side].1),
                );
                points.insert(names[side], p);
                crossed.push((names[side], d[side]));
            }
            // Two dark corners face to face touch when the middle is dark.
            let mean = v.iter().map(|g| f64::from(*g)).sum::<f64>() / 4.0;
            let joined = crossed.len() == 4 && mean < level;
            for (i, (name, leaves)) in crossed.iter().enumerate() {
                if *leaves {
                    let count = crossed.len();
                    let other = if joined { i + 1 } else { i + count - 1 } % count;
                    steps.push((*name, crossed[other].0));
                }
            }
            if steps.len() > MAX_POINTS {
                return Err(TraceError::TooComplex);
            }
        }
    }
    let mut next: HashMap<i64, i64> = steps.iter().copied().collect();
    let mut out = Vec::new();
    for (start, _) in &steps {
        let mut line = Vec::new();
        let mut name = *start;
        while let Some(following) = next.remove(&name) {
            line.extend(points.get(&name));
            name = following;
        }
        if line.len() >= 3 {
            out.push(line);
        }
    }
    Ok(out)
}

/// Evens out the stairs that pixels make.
fn soften(points: &[Point]) -> Vec<Point> {
    let count = points.len();
    let near = |i: usize| points[i % count].to_vec2();
    (0..count)
        .map(|i| ((near(i + count - 1) + near(i) * 2.0 + near(i + 1)) / 4.0).to_point())
        .collect()
}

/// Keeps the points needed to stay within `tolerance` of a closed line.
fn simplify(points: &[Point], tolerance: f64) -> Vec<usize> {
    // Start from two points far apart: both are sure to matter.
    let farthest = |from: Point| {
        (0..points.len())
            .max_by(|a, b| {
                let far = |i: usize| points[i].distance_squared(from);
                far(*a).total_cmp(&far(*b))
            })
            .unwrap_or(0)
    };
    let first = farthest(points[0]);
    let second = farthest(points[first]);
    let (low, high) = (first.min(second), first.max(second));
    let count = points.len();
    let mut keep = vec![false; count];
    keep[low] = true;
    keep[high] = true;
    let mut waiting = vec![(low, high), (high, low + count)];
    while let Some((a, b)) = waiting.pop() {
        let (start, end) = (points[a % count], points[b % count]);
        let mut worst = (tolerance, None);
        for i in a + 1..b {
            let distance = to_segment(points[i % count], start, end);
            if distance > worst.0 {
                worst = (distance, Some(i));
            }
        }
        if let Some(i) = worst.1 {
            keep[i % count] = true;
            waiting.extend([(a, i), (i, b)]);
        }
    }
    (0..count).filter(|i| keep[*i]).collect()
}

fn turn_at(points: &[Point], i: usize) -> f64 {
    let count = points.len();
    let u = points[i] - points[(i + count - 1) % count];
    let v = points[(i + 1) % count] - points[i];
    u.cross(v).atan2(u.dot(v)).abs()
}

/// Pixels blunt the corners. Puts each one where the lines through its two
/// sides meet, so that squares stay square.
fn sharpen(points: &[Point], kept: &[usize], corner: f64) -> Vec<Point> {
    /// A corner never moves farther, in pixels.
    const REACH: f64 = 2.0;
    let rough: Vec<Point> = kept.iter().map(|i| points[*i]).collect();
    let count = kept.len();
    if count < 3 {
        return rough;
    }
    let sides: Vec<Option<(Point, Vec2)>> = (0..count)
        .map(|k| {
            let (from, to) = (kept[k], kept[(k + 1) % count]);
            let length = (to + points.len() - from) % points.len();
            // The ends belong to the corners.
            let skip = (length / 8).max(1);
            let inner = (skip..=length.checked_sub(skip)?)
                .map(|i| points[(from + i) % points.len()])
                .collect::<Vec<_>>();
            (inner.len() >= 4).then(|| fit(&inner))
        })
        .collect();
    (0..count)
        .map(|k| {
            let old = rough[k];
            let (Some((a, u)), Some((b, v))) = (sides[(k + count - 1) % count], sides[k]) else {
                return old;
            };
            let cross = u.cross(v);
            if turn_at(&rough, k) <= corner || cross.abs() < 0.2 {
                return old;
            }
            let met = a + u * ((b - a).cross(v) / cross);
            if met.distance(old) <= REACH { met } else { old }
        })
        .collect()
}

/// Line that passes best through the points: one of its points, and its
/// direction.
fn fit(points: &[Point]) -> (Point, Vec2) {
    let count = points.len() as f64;
    let mean = points.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / count;
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for p in points {
        let d = p.to_vec2() - mean;
        xx += d.x * d.x;
        xy += d.x * d.y;
        yy += d.y * d.y;
    }
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    (mean.to_point(), Vec2::from_angle(angle))
}

fn to_segment(p: Point, a: Point, b: Point) -> f64 {
    let edge = b - a;
    let length = edge.hypot2();
    let t = if length > 0.0 {
        ((p - a).dot(edge) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + edge * t)
}

/// Adds the contour, with curves through the points that are not corners.
/// Curves leave the straight line by `tolerance` at most.
fn round(
    path: &mut BezPath,
    points: &[Point],
    corner: f64,
    tolerance: f64,
    place: impl Fn(Point) -> Point,
) {
    let count = points.len();
    let direction = |i: usize| {
        let before = points[(i + count - 1) % count];
        let after = points[(i + 1) % count];
        // The longer side weighs more, so that straight lines stay straight.
        let along = after - before;
        (turn_at(points, i) <= corner && along.hypot2() > 0.0).then(|| along.normalize())
    };
    let directions: Vec<Option<Vec2>> = (0..count).map(direction).collect();
    path.move_to(place(points[0]));
    for i in 0..count {
        let next = (i + 1) % count;
        let (a, b) = (points[i], points[next]);
        let edge = b - a;
        let length = edge.hypot();
        let handle = |direction: Option<Vec2>| {
            let direction = direction?;
            let lean = (direction.cross(edge) / length).abs();
            let reach = (length / 3.0).min(tolerance / (0.75 * lean).max(1e-9));
            Some(direction * reach)
        };
        match (handle(directions[i]), handle(directions[next])) {
            (None, None) if next == 0 => {}
            (None, None) => path.line_to(place(b)),
            (from, to) => path.curve_to(
                place(a + from.unwrap_or(edge / 3.0)),
                place(b - to.unwrap_or(edge / 3.0)),
                place(b),
            ),
        }
    }
    path.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{FillRule, Region, flatten};
    use kurbo::Shape;

    /// One pixel is 0.1 mm. `ink` says how dark a point is, from 0 to 1.
    fn picture(w: u32, h: u32, ink: impl Fn(f64, f64) -> f64) -> ImageData {
        let pixels = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| {
                let v = ink(f64::from(x) + 0.5, f64::from(y) + 0.5);
                (255.0 * (1.0 - v.clamp(0.0, 1.0))).round() as u8
            })
            .collect();
        ImageData::new(w, h, 0.1, pixels).unwrap()
    }

    fn area(path: &BezPath) -> f64 {
        Region::from_polylines(&flatten(path, 0.001), FillRule::EvenOdd).area()
    }

    fn disc(cx: f64, cy: f64, r: f64) -> impl Fn(f64, f64) -> f64 {
        // One pixel of soft edge, as any drawing program makes.
        move |x, y| r - (x - cx).hypot(y - cy) + 0.5
    }

    #[test]
    fn a_disc_keeps_its_size_and_place() {
        let image = picture(300, 200, disc(120.0, 80.0, 60.0));
        for smoothing in [0.0, 0.4, 1.0] {
            let options = TraceOptions {
                smoothing,
                ..TraceOptions::default()
            };
            let path = trace(&image, &options).unwrap();
            let b = path.bounding_box();
            // Center at (120, 80) px: 3 mm left of the middle, 2 mm above.
            assert!((b.center().x + 3.0).abs() < 0.1, "{b:?}");
            assert!((b.center().y - 2.0).abs() < 0.1, "{b:?}");
            assert!((b.width() - 12.0).abs() < 0.3, "{b:?}");
            let exact = std::f64::consts::PI * 36.0;
            assert!((area(&path) / exact - 1.0).abs() < 0.03, "{smoothing}");
            // Few points: it is meant to be edited by hand afterwards.
            assert!(path.elements().len() < 130, "{}", path.elements().len());
        }
    }

    #[test]
    fn corners_stay_sharp() {
        let image = picture(200, 200, |x, y| {
            f64::from(u8::from(
                (50.0..150.0).contains(&x) && (40.0..160.0).contains(&y),
            ))
        });
        let path = trace(&image, &TraceOptions::default()).unwrap();
        assert!((area(&path) - 120.0).abs() < 0.1, "{}", area(&path));
        let corner = Point::new(-5.0, 6.0);
        let nearest = flatten(&path, 0.001)[0]
            .points
            .iter()
            .map(|p| p.distance(corner))
            .fold(f64::MAX, f64::min);
        assert!(nearest < 0.01, "{nearest}");
    }

    #[test]
    fn holes_and_edges_of_the_picture() {
        // Dark up to the borders, with a round hole.
        let hole = disc(100.0, 100.0, 40.0);
        let image = picture(200, 200, |x, y| 1.0 - hole(x, y));
        let path = trace(&image, &TraceOptions::default()).unwrap();
        assert_eq!(flatten(&path, 0.01).len(), 2);
        let exact = 400.0 - std::f64::consts::PI * 16.0;
        assert!((area(&path) / exact - 1.0).abs() < 0.02);
    }

    #[test]
    fn pixels_that_touch_by_a_corner_still_close() {
        // Every kind of cell, among them the ambiguous ones.
        let mut seed = 7_u32;
        let pixels: Vec<u8> = (0..60 * 60)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if seed >> 31 == 0 { 0 } else { 255 }
            })
            .collect();
        let dark = pixels.iter().filter(|p| **p == 0).count() as f64;
        let image = ImageData::new(60, 60, 1.0, pixels).unwrap();
        let lines = contours(&image, 127).unwrap();
        let signed: f64 = lines
            .iter()
            .map(|l| Polyline::closed(l.clone()).signed_area())
            .sum();
        assert!((signed.abs() / dark - 1.0).abs() < 0.15, "{signed} {dark}");
    }

    #[test]
    fn spots_are_ignored_and_empty_pictures_refused() {
        let dot = |x: f64, y: f64| f64::from(u8::from(x < 3.0 && y < 3.0));
        let image = picture(100, 100, |x, y| dot(x, y) + disc(60.0, 60.0, 20.0)(x, y));
        let path = trace(&image, &TraceOptions::default()).unwrap();
        assert_eq!(flatten(&path, 0.01).len(), 1);
        for ink in [0.0, 0.3] {
            let blank = picture(20, 20, |_, _| ink);
            assert_eq!(
                trace(&blank, &TraceOptions::default()),
                Err(TraceError::Nothing)
            );
        }
    }

    #[test]
    fn the_threshold_falls_between_ink_and_paper() {
        let image = picture(100, 100, |x, _| if x < 30.0 { 0.8 } else { 0.1 });
        let level = best_threshold(&image);
        assert!((60..220).contains(&level), "{level}");
        // A picture with one colour has no good answer, but must not fail.
        best_threshold(&picture(5, 5, |_, _| 1.0));
    }
}
