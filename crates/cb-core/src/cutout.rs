//! Separates the subject of a photo from its background.
//!
//! The colours of the background are learnt from the edges of the photo, those
//! of the subject from the rest, and the border goes where the two are the
//! least alike. The user corrects with a few strokes. The border is searched
//! on a small copy, then follows the real edges of the photo.

use crate::geom::{FillRule, Join, Polyline, Region, flatten};
use crate::image::ImageData;
use crate::photo::Plane;
use crate::trace::{TraceOptions, trace};
use kurbo::BezPath;

/// Side of the copy used to separate the two.
const SIDE: usize = 340;
/// Side of the copy used to follow the edges.
const FINE: usize = 1100;
/// Colours that describe each of the two.
const GROUPS: usize = 5;
const ROUNDS: usize = 5;

/// Small copy of a photo in colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Tint {
    width: usize,
    height: usize,
    colors: Vec<[f32; 3]>,
}

impl Tint {
    /// From rows of red, green and blue bytes.
    pub fn new(width: usize, height: usize, rgb: &[u8]) -> Option<Self> {
        if width == 0 || height == 0 || width.checked_mul(height)?.checked_mul(3)? != rgb.len() {
            return None;
        }
        let step = width.max(height).div_ceil(SIDE);
        let (w, h) = (width.div_ceil(step), height.div_ceil(step));
        let mut colors = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0_f32; 3];
                let mut count = 0.0;
                for j in y * step..((y + 1) * step).min(height) {
                    for i in x * step..((x + 1) * step).min(width) {
                        let at = (j * width + i) * 3;
                        for (s, v) in sum.iter_mut().zip(&rgb[at..at + 3]) {
                            *s += f32::from(*v);
                        }
                        count += 1.0;
                    }
                }
                colors.push(sum.map(|s| s / count));
            }
        }
        Some(Self {
            width: w,
            height: h,
            colors,
        })
    }

    /// Without its colours, a photo is harder to separate.
    pub fn from_gray(image: &ImageData) -> Self {
        let rgb: Vec<u8> = image.pixels.iter().flat_map(|p| [*p; 3]).collect();
        let (w, h) = (image.width_px as usize, image.height_px as usize);
        // The sizes of a picture always match.
        Self::new(w, h, &rgb).unwrap_or(Self {
            width: 1,
            height: 1,
            colors: vec![[255.0; 3]],
        })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Red, green and blue bytes, to show it.
    pub fn bytes(&self) -> impl Iterator<Item = [u8; 3]> + '_ {
        // Averages of bytes.
        self.colors.iter().map(|c| c.map(|v| v.round() as u8))
    }

    fn matches(&self, image: &ImageData) -> bool {
        let step = image.width_px.max(image.height_px).div_ceil(SIDE as u32);
        let size = |v: u32| v.div_ceil(step.max(1)) as usize;
        (self.width, self.height) == (size(image.width_px), size(image.height_px))
    }
}

/// A stroke of the user: places from 0 to 1 across and down the photo, and a
/// radius as a part of its width.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub keep: bool,
    pub points: Vec<[f32; 2]>,
    pub radius: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hint {
    None,
    Keep,
    Drop,
}

fn hints(tint: &Tint, marks: &[Mark]) -> Vec<Hint> {
    let (w, h) = (tint.width, tint.height);
    let mut out = vec![Hint::None; w * h];
    // The subject may touch the bottom, as in a portrait.
    let rim = (w.min(h) / 50).max(1);
    for (i, hint) in out.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        if y < rim || ((x < rim || x + rim >= w) && y * 5 < h * 4) {
            *hint = Hint::Drop;
        }
    }
    for mark in marks {
        let hint = if mark.keep { Hint::Keep } else { Hint::Drop };
        let scale = (w as f32, h as f32);
        let radius = (mark.radius * scale.0).max(0.8);
        let mut dab = |x: f32, y: f32| {
            let low = |v: f32| (v - radius).floor().max(0.0) as usize;
            let high = |v: f32, most: usize| ((v + radius).ceil().max(0.0) as usize).min(most);
            for j in low(y)..high(y, h) {
                for i in low(x)..high(x, w) {
                    let far = (i as f32 + 0.5 - x).hypot(j as f32 + 0.5 - y);
                    if far <= radius {
                        out[j * w + i] = hint;
                    }
                }
            }
        };
        let place = |p: &[f32; 2]| (p[0] * scale.0, p[1] * scale.1);
        let finite = |p: &&[f32; 2]| p.iter().all(|v| (-2.0..=3.0).contains(v));
        let points: Vec<(f32, f32)> = mark.points.iter().filter(finite).map(place).collect();
        if let Some(p) = points.first() {
            dab(p.0, p.1);
        }
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let steps = ((b.0 - a.0).hypot(b.1 - a.1) / (radius * 0.5))
                .ceil()
                .max(1.0);
            for i in 1..=steps as usize {
                let t = i as f32 / steps;
                dab(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
        }
    }
    out
}

/// One colour and how much it varies.
#[derive(Clone, Copy)]
struct Group {
    mean: [f32; 3],
    /// Inverse of the covariance, by rows.
    inverse: [[f32; 3]; 3],
    /// What does not depend on the colour of a point.
    base: f32,
}

/// The colours of the subject or of the background.
struct Palette(Vec<Group>);

impl Palette {
    /// `points` are the colours, with the group each one is in.
    fn learn(points: &[([f32; 3], usize)]) -> Self {
        let mut groups = Vec::new();
        for k in 0..GROUPS {
            let mine = || points.iter().filter(|p| p.1 == k).map(|p| p.0);
            let count = mine().count();
            if count < 4 {
                continue;
            }
            let n = count as f64;
            let mut mean = [0.0_f64; 3];
            for c in mine() {
                for i in 0..3 {
                    mean[i] += f64::from(c[i]) / n;
                }
            }
            let mut m = [[0.0_f64; 3]; 3];
            for c in mine() {
                for i in 0..3 {
                    for j in 0..3 {
                        let (a, b) = (f64::from(c[i]) - mean[i], f64::from(c[j]) - mean[j]);
                        m[i][j] += a * b / n;
                    }
                }
            }
            // A plain colour still varies a little.
            for (i, row) in m.iter_mut().enumerate() {
                row[i] += 12.0;
            }
            let minor = |r: usize, c: usize| {
                let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
                let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
                m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
            };
            let det = (0..3).map(|c| m[0][c] * minor(0, c)).sum::<f64>().max(1e-6);
            let mut inverse = [[0.0_f32; 3]; 3];
            for (r, row) in inverse.iter_mut().enumerate() {
                for (c, v) in row.iter_mut().enumerate() {
                    *v = (minor(c, r) / det) as f32;
                }
            }
            let weight = n / points.len() as f64;
            groups.push(Group {
                mean: mean.map(|v| v as f32),
                inverse,
                base: (0.5 * det.ln() - weight.ln()) as f32,
            });
        }
        Self(groups)
    }

    fn cost(group: &Group, color: [f32; 3]) -> f32 {
        let d: [f32; 3] = std::array::from_fn(|i| color[i] - group.mean[i]);
        let mut sum = 0.0;
        for i in 0..3 {
            for j in 0..3 {
                sum += d[i] * group.inverse[i][j] * d[j];
            }
        }
        group.base + 0.5 * sum
    }

    /// Nearest group, and how unlikely the colour is.
    fn nearest(&self, color: [f32; 3]) -> (usize, f32) {
        self.0
            .iter()
            .map(|g| Self::cost(g, color))
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((0, 1e3))
    }
}

/// Splits colours in a few groups, always in the same way.
fn groups(colors: &[[f32; 3]]) -> Vec<([f32; 3], usize)> {
    let far = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>();
    // Enough of them to know the colours.
    let step = colors.len().div_ceil(6000).max(1);
    let some: Vec<[f32; 3]> = colors.iter().copied().step_by(step).collect();
    let Some(first) = some.first() else {
        return Vec::new();
    };
    // Each new center is the colour the farthest from the others.
    let mut centers = vec![*first];
    while centers.len() < GROUPS {
        let gap = |c: &[f32; 3]| {
            let gaps = centers.iter().map(|k| far(c, k));
            gaps.fold(f32::INFINITY, f32::min)
        };
        let next = some.iter().max_by(|a, b| gap(a).total_cmp(&gap(b)));
        centers.push(next.copied().unwrap_or(*first));
    }
    let nearest = |c: &[f32; 3], centers: &[[f32; 3]]| {
        (0..centers.len())
            .min_by(|a, b| far(c, &centers[*a]).total_cmp(&far(c, &centers[*b])))
            .unwrap_or(0)
    };
    for _ in 0..8 {
        let mut sums = vec![([0.0_f32; 3], 0.0_f32); GROUPS];
        for c in &some {
            let sum = &mut sums[nearest(c, &centers)];
            (0..3).for_each(|i| sum.0[i] += c[i]);
            sum.1 += 1.0;
        }
        for (center, (sum, count)) in centers.iter_mut().zip(sums) {
            if count > 0.0 {
                *center = sum.map(|v| v / count);
            }
        }
    }
    colors.iter().map(|c| (*c, nearest(c, &centers))).collect()
}

/// Right, left, down, up, then the corners. The opposite of `d` is `d ^ 1`.
const AROUND: [(isize, isize); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (-1, -1),
    (-1, 1),
    (1, -1),
];
const ROOT: u8 = 8;
const LOST: u8 = 9;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Free,
    Keep,
    Drop,
}

/// Cheapest border between two sides, found by growing a tree from each one
/// (Boykov and Kolmogorov, 2004).
struct Border {
    width: usize,
    height: usize,
    /// What can still go from a point to each neighbour.
    room: Vec<[i32; 8]>,
    /// What can still come from the kept side, or go to the other one when
    /// negative.
    pull: Vec<i32>,
    side: Vec<Side>,
    parent: Vec<u8>,
    /// Steps to the root, right only when `seen` is the current round.
    depth: Vec<u32>,
    seen: Vec<u32>,
    round: u32,
    active: std::collections::VecDeque<usize>,
    waiting: Vec<bool>,
    lost: Vec<usize>,
}

impl Border {
    fn new(width: usize, height: usize, room: Vec<[i32; 8]>, pull: Vec<i32>) -> Self {
        let count = width * height;
        let mut border = Self {
            width,
            height,
            room,
            side: pull
                .iter()
                .map(|p| match p.signum() {
                    1 => Side::Keep,
                    -1 => Side::Drop,
                    _ => Side::Free,
                })
                .collect(),
            pull,
            parent: vec![ROOT; count],
            depth: vec![1; count],
            seen: vec![0; count],
            round: 0,
            active: std::collections::VecDeque::new(),
            waiting: vec![false; count],
            lost: Vec::new(),
        };
        for p in 0..count {
            if border.side[p] != Side::Free {
                border.wake(p);
            }
        }
        border
    }

    fn next(&self, p: usize, way: usize) -> Option<usize> {
        let (dx, dy) = AROUND[way];
        let x = (p % self.width).checked_add_signed(dx)?;
        let y = (p / self.width).checked_add_signed(dy)?;
        (x < self.width && y < self.height).then_some(y * self.width + x)
    }

    fn wake(&mut self, p: usize) {
        if !self.waiting[p] {
            self.waiting[p] = true;
            self.active.push_back(p);
        }
    }

    /// Room along the tree from the root towards `p`, through its neighbour.
    fn link(&self, side: Side, p: usize, way: usize, q: usize) -> i32 {
        if side == Side::Keep {
            self.room[q][way ^ 1]
        } else {
            self.room[p][way]
        }
    }

    /// Grows the tree of `p`. Gives the first way to the other tree.
    fn grow(&mut self, p: usize) -> Option<(usize, usize)> {
        let side = self.side[p];
        for way in 0..8 {
            let Some(q) = self.next(p, way) else {
                continue;
            };
            let open = if side == Side::Keep {
                self.room[p][way]
            } else {
                self.room[q][way ^ 1]
            };
            if open <= 0 {
                continue;
            }
            if self.side[q] == Side::Free {
                self.side[q] = side;
                // Below 8.
                self.parent[q] = (way ^ 1) as u8;
                self.depth[q] = self.depth[p] + 1;
                self.seen[q] = self.seen[p];
                self.wake(q);
            } else if self.side[q] != side {
                return Some(if side == Side::Keep {
                    (p, way)
                } else {
                    (q, way ^ 1)
                });
            }
        }
        None
    }

    /// Points from `p` to its root, with the way to the next one.
    fn walk(&self, p: usize) -> (Vec<(usize, usize, usize)>, usize) {
        let mut steps = Vec::new();
        let mut at = p;
        while self.parent[at] < ROOT {
            let way = usize::from(self.parent[at]);
            let Some(q) = self.next(at, way) else {
                break;
            };
            steps.push((at, way, q));
            at = q;
        }
        (steps, at)
    }

    /// Sends all it can through the way found.
    fn push(&mut self, p: usize, way: usize) {
        let Some(q) = self.next(p, way) else {
            return;
        };
        let (keep, keep_root) = self.walk(p);
        let (drop, drop_root) = self.walk(q);
        let mut most = self.room[p][way]
            .min(self.pull[keep_root])
            .min(-self.pull[drop_root]);
        for (_, way, q) in &keep {
            most = most.min(self.room[*q][way ^ 1]);
        }
        for (p, way, _) in &drop {
            most = most.min(self.room[*p][*way]);
        }
        self.room[p][way] -= most;
        self.room[q][way ^ 1] += most;
        for (p, way, q) in keep {
            self.room[q][way ^ 1] -= most;
            self.room[p][way] += most;
            if self.room[q][way ^ 1] == 0 {
                self.lose(p);
            }
        }
        for (p, way, q) in drop {
            self.room[p][way] -= most;
            self.room[q][way ^ 1] += most;
            if self.room[p][way] == 0 {
                self.lose(p);
            }
        }
        self.pull[keep_root] -= most;
        self.pull[drop_root] += most;
        for root in [keep_root, drop_root] {
            if self.pull[root] == 0 {
                self.lose(root);
            }
        }
    }

    fn lose(&mut self, p: usize) {
        self.parent[p] = LOST;
        self.lost.push(p);
    }

    /// Steps to the root, or `None` when the branch is cut.
    fn reach(&mut self, p: usize) -> Option<u32> {
        let mut at = p;
        let mut steps = 0;
        let base = loop {
            if self.seen[at] == self.round {
                break self.depth[at];
            }
            match self.parent[at] {
                ROOT => {
                    self.seen[at] = self.round;
                    self.depth[at] = 1;
                    break 1;
                }
                LOST => return None,
                way => at = self.next(at, usize::from(way))?,
            }
            steps += 1;
        };
        // Written on the way, so that the next search stops sooner.
        let mut depth = base + steps;
        let mut at = p;
        while self.seen[at] != self.round {
            self.seen[at] = self.round;
            self.depth[at] = depth;
            depth -= 1;
            at = self.next(at, usize::from(self.parent[at]))?;
        }
        Some(base + steps)
    }

    /// Finds a new parent for a branch that was cut, or lets it go.
    fn adopt(&mut self, p: usize) {
        let side = self.side[p];
        let mut best: Option<(u32, usize)> = None;
        for way in 0..8 {
            let Some(q) = self.next(p, way) else {
                continue;
            };
            if self.side[q] != side || self.link(side, p, way, q) <= 0 {
                continue;
            }
            if let Some(depth) = self.reach(q)
                && best.is_none_or(|(d, _)| depth < d)
            {
                best = Some((depth, way));
            }
        }
        if let Some((depth, way)) = best {
            // Below 8.
            self.parent[p] = way as u8;
            self.depth[p] = depth + 1;
            self.seen[p] = self.round;
            return;
        }
        for way in 0..8 {
            let Some(q) = self.next(p, way) else {
                continue;
            };
            if self.side[q] != side {
                continue;
            }
            if self.link(side, p, way, q) > 0 {
                self.wake(q);
            }
            if usize::from(self.parent[q]) == way ^ 1 {
                self.lose(q);
            }
        }
        self.side[p] = Side::Free;
    }

    /// True for the kept points.
    fn solve(mut self) -> Vec<bool> {
        while let Some(p) = self.active.pop_front() {
            self.waiting[p] = false;
            while self.side[p] != Side::Free {
                let Some((from, way)) = self.grow(p) else {
                    break;
                };
                self.push(from, way);
                self.round += 1;
                while let Some(lost) = self.lost.pop() {
                    self.adopt(lost);
                }
            }
        }
        self.side.iter().map(|s| *s == Side::Keep).collect()
    }
}

/// Colours that the edges of the photo do not have.
fn first_guess(tint: &Tint, hints: &[Hint]) -> Vec<bool> {
    let (w, h) = (tint.width, tint.height);
    let rim = (w.min(h) / 16).max(1);
    let at_edge = |i: usize| {
        let (x, y) = (i % w, i / w);
        y < rim || ((x < rim || x + rim >= w) && y * 5 < h * 4)
    };
    let mut edge: Vec<[f32; 3]> = (0..w * h)
        .filter(|i| hints[*i] == Hint::Drop || (at_edge(*i) && hints[*i] == Hint::None))
        .map(|i| tint.colors[i])
        .collect();
    // The ground is often seen in the lower corners only. The shoulders of a
    // portrait are there too, so going down stops where the colour jumps.
    let start = (h * 4 / 5).min(h - 1);
    for side in [0, w - rim.min(w)] {
        let row = |y: usize| -> [f32; 3] {
            let mut sum = [0.0; 3];
            for c in &tint.colors[y * w + side..(y * w + side + rim).min((y + 1) * w)] {
                (0..3).for_each(|i| sum[i] += c[i] / rim as f32);
            }
            sum
        };
        let mut before = row(start);
        for y in start + 1..h {
            let now = row(y);
            if (0..3).any(|i| (now[i] - before[i]).abs() > 14.0) {
                break;
            }
            // Follows slow changes.
            (0..3).for_each(|i| before[i] = before[i] * 0.7 + now[i] * 0.3);
            edge.extend(&tint.colors[y * w + side..(y * w + side + rim).min((y + 1) * w)]);
        }
    }
    let palette = Palette::learn(&groups(&edge));
    let mut costs: Vec<f32> = edge.iter().map(|c| palette.nearest(*c).1).collect();
    costs.sort_by(f32::total_cmp);
    let usual = costs.get(costs.len() * 9 / 10).copied().unwrap_or(0.0);
    let guess = |limit: f32| -> Vec<bool> {
        let pairs = tint.colors.iter().zip(hints);
        pairs
            .map(|(c, hint)| match hint {
                Hint::Keep => true,
                Hint::Drop => false,
                Hint::None => palette.nearest(*c).1 > limit,
            })
            .collect()
    };
    let keep = guess(usual + 4.0);
    if keep.iter().filter(|k| **k).count() * 40 > keep.len() {
        return keep;
    }
    // The subject looks like the edges: it is more likely in the middle.
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let u = (x as f32 + 0.5) / w as f32 - 0.5;
            let v = (y as f32 + 0.5) / h as f32 - 0.55;
            hints[i] == Hint::Keep || (hints[i] == Hint::None && u.hypot(v) < 0.33)
        })
        .collect()
}

/// Subject of the small copy.
fn separate(tint: &Tint, hints: &[Hint]) -> Vec<bool> {
    let (w, h) = (tint.width, tint.height);
    let colors = &tint.colors;
    let far = |a: usize, b: usize| {
        let d = |i: usize| (colors[a][i] - colors[b][i]).powi(2);
        d(0) + d(1) + d(2)
    };
    // How different two neighbours usually are.
    let (mut sum, mut count) = (0.0_f64, 0.0_f64);
    for y in 0..h {
        for x in 0..w {
            let p = y * w + x;
            if x + 1 < w {
                sum += f64::from(far(p, p + 1));
                count += 1.0;
            }
            if y + 1 < h {
                sum += f64::from(far(p, p + w));
                count += 1.0;
            }
        }
    }
    let beta = (0.5 * count / sum.max(1e-3)).min(1e3) as f32;
    // Hundredths, to work on whole numbers.
    const UNIT: f32 = 100.0;
    let room: Vec<[i32; 8]> = (0..w * h)
        .map(|p| {
            std::array::from_fn(|way| {
                let (dx, dy) = AROUND[way];
                let x = (p % w).checked_add_signed(dx).filter(|x| *x < w);
                let y = (p / w).checked_add_signed(dy).filter(|y| *y < h);
                let (Some(x), Some(y)) = (x, y) else {
                    return 0;
                };
                let length = if way < 4 {
                    1.0
                } else {
                    std::f32::consts::SQRT_2
                };
                (UNIT * (2.0 + 48.0 * (-beta * far(p, y * w + x)).exp()) / length) as i32
            })
        })
        .collect();
    let mut keep = first_guess(tint, hints);
    for _ in 0..ROUNDS {
        let of = |side: bool| -> Vec<[f32; 3]> {
            let mine = keep.iter().zip(colors).filter(|(k, _)| **k == side);
            mine.map(|(_, c)| *c).collect()
        };
        let (inside, outside) = (of(true), of(false));
        if inside.len() < 20 || outside.len() < 20 {
            break;
        }
        let (inside, outside) = (
            Palette::learn(&groups(&inside)),
            Palette::learn(&groups(&outside)),
        );
        let pull: Vec<i32> = colors
            .iter()
            .zip(hints)
            .map(|(c, hint)| match hint {
                Hint::Keep => 10_000_000,
                Hint::Drop => -10_000_000,
                Hint::None => {
                    let gap = outside.nearest(*c).1 - inside.nearest(*c).1;
                    (gap.clamp(-60.0, 60.0) * UNIT) as i32
                }
            })
            .collect();
        let new = Border::new(w, h, room.clone(), pull).solve();
        let changed = new.iter().zip(&keep).filter(|(a, b)| a != b).count();
        keep = new;
        if changed * 1000 < keep.len() {
            break;
        }
    }
    tidy(&mut keep, hints, w);
    keep
}

/// Drops the crumbs around the subject and fills the small holes in it.
fn tidy(keep: &mut [bool], hints: &[Hint], width: usize) {
    let mut seen = vec![false; keep.len()];
    let mut spots: Vec<(Vec<usize>, bool)> = Vec::new();
    for start in 0..keep.len() {
        if std::mem::replace(&mut seen[start], true) {
            continue;
        }
        let side = keep[start];
        let mut spot = vec![start];
        let mut next = 0;
        while let Some(p) = spot.get(next).copied() {
            next += 1;
            let x = p % width;
            let near = [
                (x > 0).then(|| p - 1),
                (x + 1 < width).then_some(p + 1),
                p.checked_sub(width),
                Some(p + width).filter(|q| *q < keep.len()),
            ];
            for q in near.into_iter().flatten() {
                if keep[q] == side && !std::mem::replace(&mut seen[q], true) {
                    spot.push(q);
                }
            }
        }
        spots.push((spot, side));
    }
    let largest = spots.iter().filter(|s| s.1).map(|s| s.0.len()).max();
    let largest = largest.unwrap_or(0);
    for (spot, side) in spots {
        let wanted = if side { Hint::Keep } else { Hint::Drop };
        let small = if side {
            spot.len() * 20 < largest
        } else {
            spot.len() * 150 < largest
        };
        if small && !spot.iter().any(|p| hints[*p] == wanted) {
            spot.iter().for_each(|p| keep[*p] = !side);
        }
    }
}

/// Mask of the photo: 255 on the subject, 0 on the background.
pub fn cut_out(image: &ImageData, tint: Option<&Tint>, marks: &[Mark]) -> Vec<u8> {
    let gray;
    let tint = match tint.filter(|t| t.matches(image)) {
        Some(tint) => tint,
        None => {
            gray = Tint::from_gray(image);
            &gray
        }
    };
    let keep = separate(tint, &hints(tint, marks));
    follow_edges(image, tint, &keep)
}

/// Same border on the whole photo, moved to the edges it shows (guided filter
/// of He, Sun and Tang, 2010).
fn follow_edges(image: &ImageData, tint: &Tint, keep: &[bool]) -> Vec<u8> {
    let rough = Plane {
        width: tint.width,
        height: tint.height,
        data: keep.iter().map(|k| f32::from(u8::from(*k))).collect(),
    };
    let plain = ImageData {
        mask: None,
        ..image.clone()
    };
    let guide = crate::photo::small(&plain, FINE);
    let (w, h) = (guide.width, guide.height);
    let part = |v: usize, count: usize| (v as f32 + 0.5) / count as f32;
    let wide = Plane {
        width: w,
        height: h,
        data: (0..w * h)
            .map(|i| rough.between(part(i % w, w), part(i / w, h)))
            .collect(),
    };
    // About one point and a half of the small copy.
    let radius = (w.max(h) * 3 / (2 * SIDE)).max(1);
    let mean = guide.blur(radius);
    let soft = wide.blur(radius);
    let both = guide.zip(&wide, |a, b| a * b).blur(radius);
    let square = guide.zip(&guide, |a, b| a * b).blur(radius);
    let spread = square.zip(&mean, |s, m| (s - m * m).max(0.0));
    let slope = both
        .zip(&mean.zip(&soft, |a, b| a * b), |a, b| a - b)
        .zip(&spread, |c, v| c / (v + 0.0015));
    let base = soft.zip(&slope.zip(&mean, |a, m| a * m), |s, v| s - v);
    let (slope, base) = (slope.blur(radius), base.blur(radius));
    let (columns, rows) = (image.width_px as usize, image.height_px as usize);
    let mut out = Vec::with_capacity(image.pixels.len());
    for (y, line) in image.pixels.chunks(columns).enumerate() {
        let v = part(y, rows);
        for (x, p) in line.iter().enumerate() {
            let u = part(x, columns);
            let gray = f32::from(*p) / 255.0;
            let kept = slope.between(u, v) * gray + base.between(u, v);
            // A laser needs a clear edge.
            let kept = ((kept - 0.5) * 3.0 + 0.5).clamp(0.0, 1.0);
            out.push((kept * 255.0).round() as u8);
        }
    }
    out
}

/// Line around what the mask keeps, `distance_mm` away, in the coordinates of
/// the picture. Its holes and its narrow gaps are closed.
pub fn contour(image: &ImageData, distance_mm: f64) -> Option<BezPath> {
    let mask = image.mask.as_ref()?;
    if !(0.0..=100.0).contains(&distance_mm) {
        return None;
    }
    let mut shape = image.clone();
    shape.mask = None;
    shape.pixels = std::sync::Arc::new(mask.iter().map(|m| 255 - m).collect());
    let shape = shape.reduced(900);
    let plain = ImageData::new(
        shape.width_px,
        shape.height_px,
        1.0,
        shape.pixels.as_ref().clone(),
    )?;
    let plain = ImageData {
        width_mm: image.width_mm,
        height_mm: image.height_mm,
        ..plain
    };
    let options = TraceOptions {
        speckle_px: f64::from(plain.width_px * plain.height_px) / 2000.0,
        smoothing: 0.5,
        ..TraceOptions::default()
    };
    let path = trace(&plain, &options).ok()?;
    let outer = |area: &Region| {
        let lines: Vec<Polyline> = area.contours().filter(|c| c.signed_area() > 0.0).collect();
        Region::from_polylines(&lines, FillRule::NonZero)
    };
    let area = Region::from_polylines(&flatten(&path, 0.03), FillRule::EvenOdd);
    // Out, then back: narrow gaps would be too thin to cut.
    let round = 1.0;
    let area = outer(&area.offset(distance_mm + round, Join::Round));
    let area = outer(&area.offset(-round, Join::Round));
    (!area.is_empty()).then(|| area.to_bezpath())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::flatten;

    /// Same cut found by plain search of ways, one at a time.
    fn slow(w: usize, h: usize, mut room: Vec<[i32; 8]>, pull: &[i32]) -> i64 {
        let helper = Border::new(w, h, room.clone(), pull.to_vec());
        let (from, to) = (w * h, w * h + 1);
        let mut ends: Vec<(i32, i32)> = pull.iter().map(|p| ((*p).max(0), (-*p).max(0))).collect();
        let mut total = 0_i64;
        loop {
            let mut back = vec![usize::MAX; w * h + 2];
            let mut queue: Vec<usize> = Vec::new();
            for p in 0..w * h {
                if ends[p].0 > 0 {
                    back[p] = from;
                    queue.push(p);
                }
            }
            let mut next = 0;
            while next < queue.len() && back[to] == usize::MAX {
                let p = queue[next];
                next += 1;
                if ends[p].1 > 0 {
                    back[to] = p;
                    break;
                }
                for (way, open) in room[p].iter().enumerate() {
                    if let Some(q) = helper.next(p, way)
                        && *open > 0
                        && back[q] == usize::MAX
                    {
                        back[q] = p;
                        queue.push(q);
                    }
                }
            }
            if back[to] == usize::MAX {
                return total;
            }
            let last = back[to];
            let mut steps = Vec::new();
            let mut at = last;
            while back[at] != from {
                let p = back[at];
                let way = (0..8).find(|d| helper.next(p, *d) == Some(at)).unwrap();
                steps.push((p, way, at));
                at = p;
            }
            let mut most = ends[last].1.min(ends[at].0);
            for (p, way, _) in &steps {
                most = most.min(room[*p][*way]);
            }
            for (p, way, q) in steps {
                room[p][way] -= most;
                room[q][way ^ 1] += most;
            }
            ends[last].1 -= most;
            ends[at].0 -= most;
            total += i64::from(most);
        }
    }

    #[test]
    fn the_border_is_the_cheapest_one() {
        let mut seed = 7_u64;
        let mut random = |most: i32| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695);
            ((seed >> 33) % most as u64) as i32
        };
        for _ in 0..60 {
            let (w, h) = (2 + random(7) as usize, 2 + random(7) as usize);
            let mut room = vec![[0; 8]; w * h];
            let helper = Border::new(w, h, room.clone(), vec![0; w * h]);
            for p in 0..w * h {
                for way in (0..8).step_by(2) {
                    if let Some(q) = helper.next(p, way) {
                        let v = random(20);
                        room[p][way] = v;
                        room[q][way ^ 1] = v;
                    }
                }
            }
            let pull: Vec<i32> = (0..w * h).map(|_| random(61) - 30).collect();
            let keep = Border::new(w, h, room.clone(), pull.clone()).solve();
            let mut cost = 0_i64;
            for p in 0..w * h {
                let lost = if keep[p] { -pull[p] } else { pull[p] };
                cost += i64::from(lost.max(0));
                for (way, open) in room[p].iter().enumerate() {
                    if let Some(q) = helper.next(p, way)
                        && keep[p]
                        && !keep[q]
                    {
                        cost += i64::from(*open);
                    }
                }
            }
            assert_eq!(cost, slow(w, h, room, &pull));
        }
    }

    /// A subject of several colours on an uneven background.
    fn scene(w: u32, h: u32, inside: impl Fn(f64, f64) -> bool) -> (ImageData, Tint) {
        let mut rgb = Vec::new();
        let mut gray = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (f64::from(x) / f64::from(w), f64::from(y) / f64::from(h));
                let noise = f64::from((x * 7919 + y * 104_729) % 23) - 11.0;
                let c = if inside(u, v) {
                    if v < 0.5 {
                        [190.0 + noise, 120.0 + noise, 90.0]
                    } else {
                        [60.0 + noise, 60.0, 130.0 + noise]
                    }
                } else {
                    [
                        90.0 + 30.0 * v + noise,
                        140.0 + 20.0 * u + noise,
                        90.0 + noise,
                    ]
                };
                let c = c.map(|v: f64| v.clamp(0.0, 255.0) as u8);
                rgb.extend(c);
                gray.push((c.iter().map(|v| u32::from(*v)).sum::<u32>() / 3) as u8);
            }
        }
        let tint = Tint::new(w as usize, h as usize, &rgb).unwrap();
        (ImageData::new(w, h, 0.1, gray).unwrap(), tint)
    }

    fn wrong(mask: &[u8], w: u32, h: u32, inside: impl Fn(f64, f64) -> bool) -> f64 {
        let bad = mask.iter().zip(0..).filter(|(m, i)| {
            let (x, y) = (i % w, i / w);
            let (u, v) = (f64::from(x) / f64::from(w), f64::from(y) / f64::from(h));
            (**m > 127) != inside(u, v)
        });
        bad.count() as f64 / mask.len() as f64
    }

    #[test]
    fn the_subject_is_found_alone() {
        // Head and shoulders, cut by the bottom of the photo.
        let person = |u: f64, v: f64| {
            (u - 0.5).hypot((v - 0.35) * 1.2) < 0.17 || (v > 0.6 && (u - 0.5).abs() < 0.32)
        };
        let (image, tint) = scene(900, 700, person);
        let mask = cut_out(&image, Some(&tint), &[]);
        let bad = wrong(&mask, 900, 700, person);
        assert!(bad < 0.006, "{bad}");
    }

    #[test]
    fn strokes_correct_the_border() {
        // Two objects alike: only the user knows which one matters.
        let left = |u: f64, v: f64| (u - 0.27).hypot(v - 0.5) < 0.14;
        let right = |u: f64, v: f64| (u - 0.73).hypot(v - 0.5) < 0.14;
        let (image, tint) = scene(600, 500, |u, v| left(u, v) || right(u, v));
        let both = cut_out(&image, Some(&tint), &[]);
        let bad = wrong(&both, 600, 500, |u, v| left(u, v) || right(u, v));
        assert!(bad < 0.01, "{bad}");
        let marks = [Mark {
            keep: false,
            points: vec![[0.62, 0.5], [0.84, 0.5]],
            radius: 0.06,
        }];
        let one = cut_out(&image, Some(&tint), &marks);
        let bad = wrong(&one, 600, 500, left);
        assert!(bad < 0.02, "{bad}");
    }

    #[test]
    fn the_contour_goes_around() {
        let disc = |u: f64, v: f64| (u - 0.5).hypot(v - 0.5) < 0.3;
        let (mut image, tint) = scene(500, 500, disc);
        assert!(contour(&image, 2.0).is_none());
        let mask = cut_out(&image, Some(&tint), &[]);
        assert!(image.set_mask(Some(mask)));
        let path = contour(&image, 2.0).unwrap();
        let lines = flatten(&path, 0.01);
        assert_eq!(lines.len(), 1);
        for p in &lines[0].points {
            // The disc has a radius of 15 mm.
            let r = p.to_vec2().hypot();
            assert!((r - 17.0).abs() < 0.35, "{r}");
        }
        assert!(contour(&image, f64::NAN).is_none());
    }

    #[test]
    fn strange_photos_do_not_panic() {
        assert!(Tint::new(2, 2, &[0; 11]).is_none() && Tint::new(0, 0, &[]).is_none());
        for (w, h) in [(1, 1), (3, 1), (1, 9), (40, 2), (30, 30)] {
            let image = ImageData::new(w, h, 1.0, vec![128; (w * h) as usize]).unwrap();
            let marks = [Mark {
                keep: true,
                points: vec![[f32::NAN, 0.0], [0.5, 0.5], [9.0, 9.0]],
                radius: f32::NAN,
            }];
            assert_eq!(cut_out(&image, None, &marks).len(), (w * h) as usize);
        }
    }
}
