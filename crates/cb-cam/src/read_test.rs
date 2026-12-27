//! Reads the photo of a burnt [`MaterialTest`]: finds the squares, measures
//! how dark each one is, and chooses the settings.

use crate::MaterialTest;
use cb_core::ImageData;
use cb_core::kurbo::{Point, Rect, Vec2};
use cb_core::trace::best_threshold;

/// Side of the copy of the photo that is searched.
const SIDE: u32 = 900;

/// Middles of the corner squares, as parts of the photo from 0 to 1, Y down.
/// In order: lower left, lower right, upper right, upper left.
pub type Corners = [Point; 4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub column: u32,
    pub row: u32,
    pub power_pct: f64,
    pub speed_mm_min: f64,
    /// 0 is the bare material, 1 is black. Negative when it turned paler.
    pub mark: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    /// Text and filled shapes: as dark as it gets.
    Fill,
    /// Photos: dark enough, without burning what is around the dots.
    Photo,
}

/// Where the photo of a test usually is, before the user moves the corners.
pub const START: Corners = [
    Point::new(0.2, 0.8),
    Point::new(0.8, 0.8),
    Point::new(0.8, 0.2),
    Point::new(0.2, 0.2),
];

/// Place of a square between the corners, seen in perspective.
fn place(corners: &Corners, u: f64, v: f64) -> Point {
    let [a, b, c, d] = corners.map(Point::to_vec2);
    // Square to quadrilateral, with a at (0, 0), b at (1, 0) and c at (1, 1).
    let (d1, d2, s) = (b - c, d - c, a - b + c - d);
    let det = d1.cross(d2);
    if det.abs() < 1e-12 {
        return Point::ZERO;
    }
    let (g, h) = (s.cross(d2) / det, d1.cross(s) / det);
    let w = g * u + h * v + 1.0;
    if w.abs() < 1e-9 {
        return Point::ZERO;
    }
    let p = (b - a + b * g) * u + (d - a + d * h) * v + a;
    (p / w).to_point()
}

/// Perspective that sends `(column, row)` onto the photo, closest to all the
/// squares that were seen.
fn perspective(cells: &[(i64, i64, Point)]) -> Option<[f64; 8]> {
    // Normal equations of the linear form, then elimination.
    let mut m = [[0.0; 9]; 8];
    for (u, v, p) in cells {
        let (u, v) = (*u as f64, *v as f64);
        for line in [
            [u, v, 1.0, 0.0, 0.0, 0.0, -u * p.x, -v * p.x, p.x],
            [0.0, 0.0, 0.0, u, v, 1.0, -u * p.y, -v * p.y, p.y],
        ] {
            for i in 0..8 {
                for j in 0..9 {
                    m[i][j] += line[i] * line[j];
                }
            }
        }
    }
    for i in 0..8 {
        let best = (i..8).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, best);
        if m[i][i].abs() < 1e-9 {
            return None;
        }
        let pivot = m[i];
        for (j, line) in m.iter_mut().enumerate() {
            if j != i {
                let k = line[i] / pivot[i];
                line.iter_mut().zip(pivot).for_each(|(a, b)| *a -= k * b);
            }
        }
    }
    Some(std::array::from_fn(|i| m[i][8] / m[i][i]))
}

/// Dark spots of about the same size, with their boxes.
fn spots(image: &ImageData) -> Vec<Rect> {
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let limit = best_threshold(image);
    let mut waiting: Vec<bool> = image.pixels.iter().map(|p| *p <= limit).collect();
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..waiting.len() {
        if !std::mem::take(&mut waiting[start]) {
            continue;
        }
        stack.push(start);
        let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
        let mut count = 0usize;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
            count += 1;
            let sides = [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then_some(i + 1),
                (y > 0).then(|| i - w),
                (y + 1 < h).then_some(i + w),
            ];
            for next in sides.into_iter().flatten() {
                if std::mem::take(&mut waiting[next]) {
                    stack.push(next);
                }
            }
        }
        let r = Rect::new(x0 as f64, y0 as f64, x1 as f64 + 1.0, y1 as f64 + 1.0);
        let squarish = (0.6..1.7).contains(&(r.width() / r.height()));
        let edge = x0 == 0 || y0 == 0 || x1 + 1 == w || y1 + 1 == h;
        // Outlines of a cutting test count too, so the spot may be hollow.
        if squarish && !edge && r.width() >= 8.0 && count as f64 > 0.08 * r.area() {
            out.push(r);
        }
    }
    out
}

/// Evens out the light, so that a shadow on the photo is not taken for a
/// square.
fn flattened(image: &ImageData) -> ImageData {
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    // The brightest gray of each tile is the bare material.
    let tile = (w.max(h) / 6).max(1);
    let (columns, rows) = (w.div_ceil(tile), h.div_ceil(tile));
    let mut paper = vec![0.0; columns * rows];
    for (i, cell) in paper.iter_mut().enumerate() {
        let (left, top) = (i % columns * tile, i / columns * tile);
        let mut values: Vec<u8> = (top..(top + tile).min(h))
            .flat_map(|y| {
                let row = y * w;
                image.pixels[row + left..row + (left + tile).min(w)].iter()
            })
            .copied()
            .collect();
        values.sort_unstable();
        *cell = f64::from(values[values.len() * 9 / 10]).max(1.0);
    }
    let at = |x: usize, y: usize| -> f64 {
        let part = |v: usize, count: usize| {
            let v = (v as f64 / tile as f64 - 0.5).clamp(0.0, (count - 1) as f64);
            let low = v.floor() as usize;
            (low, (low + 1).min(count - 1), v.fract())
        };
        let (x0, x1, u) = part(x, columns);
        let (y0, y1, v) = part(y, rows);
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        mix(
            mix(paper[y0 * columns + x0], paper[y0 * columns + x1], u),
            mix(paper[y1 * columns + x0], paper[y1 * columns + x1], u),
            v,
        )
    };
    let pixels = image
        .pixels
        .iter()
        .enumerate()
        .map(|(i, p)| (f64::from(*p) / at(i % w, i / w) * 220.0).min(255.0) as u8)
        .collect();
    ImageData {
        pixels: std::sync::Arc::new(pixels),
        ..image.clone()
    }
}

/// Finds the squares by themselves. `None` when the user has to show them.
pub fn find(photo: &ImageData, test: &MaterialTest) -> Option<Corners> {
    if test.columns < 2 || test.rows < 2 {
        return None;
    }
    let image = flattened(&photo.reduced(SIDE));
    let mut found = spots(&image);
    // Labels are much smaller, the edge of the table is much larger.
    let mut sizes: Vec<f64> = found.iter().map(Rect::width).collect();
    sizes.sort_by(f64::total_cmp);
    let usual = *sizes.get(sizes.len() * 2 / 3)?;
    found.retain(|r| (0.7..1.4).contains(&(r.width() / usual)));
    if found.len() < 4 {
        return None;
    }
    let centers: Vec<Point> = found.iter().map(Rect::center).collect();
    // Steps between neighbours, one along the columns and one along the rows.
    let pitch = usual * (test.cell_mm + test.gap_mm) / test.cell_mm;
    let mut right = Vec::new();
    let mut up = Vec::new();
    for a in &centers {
        for b in &centers {
            let d = *b - *a;
            if (0.75..1.25).contains(&(d.hypot() / pitch)) {
                if d.x > d.y.abs() * 1.7 {
                    right.push(d);
                } else if -d.y > d.x.abs() * 1.7 {
                    up.push(d);
                }
            }
        }
    }
    let middle = |list: &mut Vec<Vec2>| -> Option<Vec2> {
        let pick = |mut v: Vec<f64>| -> Option<f64> {
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied()
        };
        Some(Vec2::new(
            pick(list.iter().map(|d| d.x).collect())?,
            pick(list.iter().map(|d| d.y).collect())?,
        ))
    };
    let (right, up) = (middle(&mut right)?, middle(&mut up)?);
    let det = right.cross(up);
    if det.abs() < 1e-6 {
        return None;
    }
    // Column and row of each spot, counted from the first one.
    let origin = centers[0];
    let index = |p: Point| {
        let d = p - origin;
        (d.cross(up) / det, right.cross(d) / det)
    };
    let cells: Vec<(i64, i64, Point)> = centers
        .iter()
        .map(|p| (index(*p), *p))
        .filter(|((u, v), _)| (u - u.round()).abs() < 0.3 && (v - v.round()).abs() < 0.3)
        .map(|((u, v), p)| (u.round() as i64, v.round() as i64, p))
        .collect();
    let (columns, rows) = (i64::from(test.columns), i64::from(test.rows));
    let u1 = cells.iter().map(|c| c.0).max()?;
    let v0 = cells.iter().map(|c| c.1).min()?;
    let u0 = cells.iter().map(|c| c.0).min()?;
    let v1 = cells.iter().map(|c| c.1).max()?;
    if u1 - u0 >= columns || v1 - v0 >= rows || cells.len() * 3 < (columns * rows) as usize {
        return None;
    }
    // The strongest squares are at the lower right: these are always seen,
    // and the missing ones are the palest, at the upper left.
    let (left, top) = (u1 - columns + 1, v0 + rows - 1);
    let (w, h) = (f64::from(image.width_px), f64::from(image.height_px));
    // Parts of the photo keep the numbers of the equations alike.
    let parts: Vec<(i64, i64, Point)> = cells
        .iter()
        .map(|(u, v, p)| (*u, *v, Point::new(p.x / w, p.y / h)))
        .collect();
    let seen = perspective(&parts).filter(|_| parts.len() >= 6);
    let corner = |u: i64, v: i64| {
        let (u, v) = (u as f64, v as f64);
        match seen {
            Some(k) => {
                let below = k[6] * u + k[7] * v + 1.0;
                Point::new(
                    (k[0] * u + k[1] * v + k[2]) / below,
                    (k[3] * u + k[4] * v + k[5]) / below,
                )
            }
            None => {
                let p = origin + right * u + up * v;
                Point::new(p.x / w, p.y / h)
            }
        }
    };
    let corners = [
        corner(left, v0),
        corner(u1, v0),
        corner(u1, top),
        corner(left, top),
    ];
    let inside = |p: &Point| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y);
    corners.iter().all(inside).then_some(corners)
}

/// Middle gray of a small square of the photo.
fn gray(photo: &ImageData, at: Point, half: f64) -> Option<f64> {
    let (w, h) = (f64::from(photo.width_px), f64::from(photo.height_px));
    let center = Point::new(at.x * w, at.y * h);
    let half = half.max(0.6);
    let clip = |v: f64, end: f64| v.clamp(0.0, end - 1.0) as usize;
    let (x0, x1) = (clip(center.x - half, w), clip(center.x + half, w));
    let (y0, y1) = (clip(center.y - half, h), clip(center.y + half, h));
    let skip = ((x1 - x0) / 40).max(1);
    let mut values: Vec<u8> = (y0..=y1)
        .step_by(skip)
        .flat_map(|y| (x0..=x1).step_by(skip).map(move |x| (x, y)))
        .filter_map(|(x, y)| photo.pixels.get(y * photo.width_px as usize + x))
        .copied()
        .collect();
    if values.is_empty() {
        return None;
    }
    let middle = values.len() / 2;
    let (_, value, _) = values.select_nth_unstable(middle);
    Some(f64::from(*value))
}

/// Middle of a square on the photo, as a part of it.
pub fn middle(corners: &Corners, test: &MaterialTest, cell: &Cell) -> Point {
    let part = |i: u32, count: u32| f64::from(i) / f64::from(count.saturating_sub(1).max(1));
    place(
        corners,
        part(cell.column, test.columns),
        part(cell.row, test.rows),
    )
}

/// How dark each square is, compared with the bare material just beside it.
pub fn measure(photo: &ImageData, corners: &Corners, test: &MaterialTest) -> Vec<Cell> {
    let last = |count: u32| f64::from(count.saturating_sub(1).max(1));
    let (columns, rows) = (last(test.columns), last(test.rows));
    let at = |u: f64, v: f64| place(corners, u / columns, v / rows);
    let (w, h) = (f64::from(photo.width_px), f64::from(photo.height_px));
    let pitch_mm = test.cell_mm + test.gap_mm;
    let mut out = Vec::new();
    for row in 0..test.rows {
        for column in 0..test.columns {
            let (u, v) = (f64::from(column), f64::from(row));
            let center = at(u, v);
            let step = at(u + 0.5, v) - at(u - 0.5, v);
            let pitch = (step.x * w).hypot(step.y * h);
            let inside = pitch * test.cell_mm / pitch_mm * 0.28;
            let Some(own) = gray(photo, center, inside) else {
                continue;
            };
            // The crossings of the gaps are farthest from any square.
            let gap = pitch * test.gap_mm / pitch_mm * 0.3;
            let mut beside: Vec<f64> = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
                .iter()
                .filter_map(|(du, dv)| gray(photo, at(u + du, v + dv), gap))
                .collect();
            beside.sort_by(f64::total_cmp);
            // A label or a finger may hide one of them.
            let Some(paper) = beside.get(beside.len() / 2) else {
                continue;
            };
            let (power_pct, speed_mm_min) = test.values(column, row);
            out.push(Cell {
                column,
                row,
                power_pct,
                speed_mm_min,
                mark: 1.0 - own / paper.max(1.0),
            });
        }
    }
    out
}

/// The square to use, as an index. `None` when nothing shows on the photo.
pub fn choose(cells: &[Cell], goal: Goal) -> Option<usize> {
    let strongest = cells.iter().map(|c| c.mark.abs()).fold(0.0, f64::max);
    if strongest < 0.08 {
        return None;
    }
    let part = match goal {
        Goal::Fill => 0.92,
        Goal::Photo => 0.72,
    };
    // Fast is better at the same shade: less time, and less heat around.
    cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.mark.abs() >= strongest * part)
        .min_by(|(_, a), (_, b)| {
            let heat = |c: &Cell| c.power_pct / c.speed_mm_min;
            heat(a)
                .total_cmp(&heat(b))
                .then(b.speed_mm_min.total_cmp(&a.speed_mm_min))
        })
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shade that a real diode gives: more heat, darker, up to a limit.
    fn shade(power: f64, speed: f64) -> f64 {
        0.85 * (1.0 - (-power / speed * 45.0).exp())
    }

    /// Photo of a test, taken from the side, with a shadow on it.
    fn photo(test: &MaterialTest, corners: &Corners, shadow: f64) -> ImageData {
        let (w, h) = (1000u32, 800u32);
        let mut pixels: Vec<u8> = (0..w * h)
            .map(|i| (205.0 * (1.0 - shadow * f64::from(i % w) / f64::from(w))) as u8)
            .collect();
        let (columns, rows) = (f64::from(test.columns - 1), f64::from(test.rows - 1));
        let half = test.cell_mm / (test.cell_mm + test.gap_mm) / 2.0;
        for row in 0..test.rows {
            for column in 0..test.columns {
                let (power, speed) = test.values(column, row);
                let dark = 1.0 - shade(power, speed);
                let mut touched = std::collections::HashSet::new();
                for i in 0..260 {
                    for j in 0..260 {
                        let part = |n: i32| (f64::from(n) / 130.0 - 1.0) * half;
                        let p = place(
                            corners,
                            (f64::from(column) + part(i)) / columns,
                            (f64::from(row) + part(j)) / rows,
                        );
                        let x = (p.x * f64::from(w)) as usize;
                        let y = (p.y * f64::from(h)) as usize;
                        touched.insert(y * w as usize + x);
                    }
                }
                for i in touched {
                    pixels[i] = (f64::from(pixels[i]) * dark) as u8;
                }
            }
        }
        ImageData::new(w, h, 0.1, pixels).unwrap()
    }

    const VIEW: Corners = [
        Point::new(0.22, 0.83),
        Point::new(0.78, 0.80),
        Point::new(0.74, 0.21),
        Point::new(0.25, 0.23),
    ];

    #[test]
    fn corners_go_where_they_should() {
        for (i, (u, v)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            assert!(place(&VIEW, u, v).distance(VIEW[i]) < 1e-9);
        }
    }

    #[test]
    fn a_test_is_read_from_its_photo() {
        let test = MaterialTest::default();
        for shadow in [0.0, 0.45] {
            let photo = photo(&test, &VIEW, shadow);
            let corners = find(&photo, &test).expect("squares not found");
            for (a, b) in corners.iter().zip(VIEW) {
                assert!(a.distance(b) < 0.02, "{corners:?}");
            }
            let cells = measure(&photo, &corners, &test);
            assert_eq!(cells.len(), 25);
            for c in &cells {
                let real = shade(c.power_pct, c.speed_mm_min);
                assert!((c.mark - real).abs() < 0.06, "{c:?} {real}");
            }
            let fill = cells[choose(&cells, Goal::Fill).unwrap()];
            let photos = cells[choose(&cells, Goal::Photo).unwrap()];
            assert!(fill.mark > photos.mark && photos.mark > 0.4);
        }
    }

    #[test]
    fn nothing_is_invented_on_an_empty_photo() {
        let test = MaterialTest::default();
        let plain = ImageData::new(400, 300, 0.1, vec![180; 120_000]).unwrap();
        assert_eq!(find(&plain, &test), None);
        let cells = measure(&plain, &START, &test);
        assert_eq!(choose(&cells, Goal::Fill), None);
        let tiny = ImageData::new(1, 1, 0.1, vec![9]).unwrap();
        assert_eq!(find(&tiny, &test), None);
        assert_eq!(measure(&tiny, &START, &test).len(), 25);
    }

    #[test]
    fn slate_turns_paler_and_is_read_too() {
        let test = MaterialTest::default();
        let mut photo = photo(&test, &VIEW, 0.0);
        let pixels = photo.pixels.iter().map(|p| 255 - p).collect();
        photo.pixels = std::sync::Arc::new(pixels);
        let cells = measure(&photo, &VIEW, &test);
        assert!(cells.iter().all(|c| c.mark < 0.02));
        assert!(choose(&cells, Goal::Fill).is_some());
    }
}
