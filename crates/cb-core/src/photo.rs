//! Looks at a picture and finds settings that keep its light, its shadows and
//! its details once it is burnt.
//!
//! A laser only makes dots of one shade, and the dots spread a little. A photo
//! sent as it is comes out dark and flat. So the light is evened out first,
//! the small details are raised, and the middle grays are made lighter.

use crate::image::{DitherMode, ImageData};

/// Side of the small copy used to look at a picture and to find its light.
const SMALL: usize = 640;
/// Larger pictures are not sharpened, to spare the memory.
const MAX_SHARPENED: usize = 40_000_000;
/// Paler than this is a white background.
const WHITE: f32 = 0.985;

/// Gray levels from 0 (black) to 1 (white).
#[derive(Clone)]
pub(crate) struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn zip(&self, other: &Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            data: self
                .data
                .iter()
                .zip(&other.data)
                .map(|(a, b)| f(*a, *b))
                .collect(),
            ..*self
        }
    }

    /// Average of the square around each point. Same cost for any radius.
    pub fn blur(&self, radius: usize) -> Self {
        let pass = |input: &[f32], length: usize| -> Vec<f32> {
            let mut out = Vec::with_capacity(input.len());
            for line in input.chunks(length) {
                let mut sum: f64 = line.iter().take(radius).map(|v| f64::from(*v)).sum();
                for i in 0..line.len() {
                    if let Some(v) = line.get(i + radius) {
                        sum += f64::from(*v);
                    }
                    if i > radius {
                        sum -= f64::from(line[i - radius - 1]);
                    }
                    let count = (i + radius).min(line.len() - 1) - i.saturating_sub(radius) + 1;
                    out.push((sum / count as f64) as f32);
                }
            }
            out
        };
        let turned = |data: &[f32], width: usize| -> Vec<f32> {
            let height = data.len() / width;
            (0..width)
                .flat_map(|x| (0..height).map(move |y| data[y * width + x]))
                .collect()
        };
        let rows = pass(&self.data, self.width);
        let columns = pass(&turned(&rows, self.width), self.height);
        Self {
            data: turned(&columns, self.height),
            ..*self
        }
    }

    /// Value between the points, for a place given from 0 to 1.
    pub fn between(&self, x: f32, y: f32) -> f32 {
        let part = |v: f32, count: usize| {
            let v = (v * count as f32 - 0.5).clamp(0.0, (count - 1) as f32);
            let low = v.floor() as usize;
            (low, (low + 1).min(count - 1), v - v.floor())
        };
        let (x0, x1, u) = part(x, self.width);
        let (y0, y1, v) = part(y, self.height);
        let at = |x: usize, y: usize| self.data[y * self.width + x];
        let top = at(x0, y0) * (1.0 - u) + at(x1, y0) * u;
        let bottom = at(x0, y1) * (1.0 - u) + at(x1, y1) * u;
        top * (1.0 - v) + bottom * v
    }

    fn mean(&self) -> f32 {
        let sum: f64 = self.data.iter().map(|v| f64::from(*v)).sum();
        (sum / self.data.len().max(1) as f64) as f32
    }
}

/// Copy of at most `side` points, each one the average of what it covers.
pub(crate) fn small(image: &ImageData, side: usize) -> Plane {
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let step = w.max(h).div_ceil(side).max(1);
    let (width, height) = (w.div_ceil(step), h.div_ceil(step));
    let mut data = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let (mut sum, mut count) = (0u64, 0u64);
            for line in y * step..((y + 1) * step).min(h) {
                let span = line * w + x * step..line * w + ((x + 1) * step).min(w);
                count += span.len() as u64;
                let part = &image.pixels[span.clone()];
                sum += match &image.mask {
                    None => part.iter().map(|p| u64::from(*p)).sum::<u64>(),
                    // What was cut out counts as a white background.
                    Some(mask) => part
                        .iter()
                        .zip(&mask[span])
                        .map(|(p, m)| u64::from(on_white(*p, *m)))
                        .sum(),
                };
            }
            data.push(sum as f32 / (count.max(1) as f32 * 255.0));
        }
    }
    Plane {
        width,
        height,
        data,
    }
}

/// The light of a scene without its details, and without halos at the edges:
/// `a * gray + b` at each point.
struct Light {
    a: Plane,
    b: Plane,
    mean: f32,
    /// Darkest gray of the subject, and the distance to its palest one. A
    /// photo taken in the dark is treated like any other.
    low: f32,
    span: f32,
}

/// Grays of the subject, sorted. A plain white background says nothing.
fn subject(gray: &Plane) -> Vec<f32> {
    let some: Vec<f32> = gray.data.iter().copied().filter(|v| *v < WHITE).collect();
    let mut some = if some.len() * 50 < gray.data.len() {
        gray.data.clone()
    } else {
        some
    };
    some.sort_by(f32::total_cmp);
    some
}

impl Light {
    fn new(gray: &Plane) -> Self {
        // Larger steps are edges, the rest is detail.
        const EDGE: f32 = 0.004;
        let sorted = subject(gray);
        let low = level_at(&sorted, 0.01);
        let span = (level_at(&sorted, 0.99) - low).max(0.05);
        let gray = &gray.zip(gray, |v, _| (v - low) / span);
        let radius = (gray.width.min(gray.height) / 14).max(1);
        let mean = gray.blur(radius);
        let square = gray.zip(gray, |a, b| a * b).blur(radius);
        let a = square.zip(&mean, |s, m| {
            let variance = (s - m * m).max(0.0);
            variance / (variance + EDGE)
        });
        let b = mean.zip(&a, |m, a| m * (1.0 - a));
        Self {
            a: a.blur(radius),
            b: b.blur(radius),
            mean: gray.mean(),
            low,
            span,
        }
    }

    fn relative(&self, gray: f32) -> f32 {
        (gray - self.low) / self.span
    }

    /// Light at a place, for a relative gray.
    fn at(&self, x: f32, y: f32, relative: f32) -> f32 {
        self.a.between(x, y) * relative + self.b.between(x, y)
    }
}

/// Evens out the light and raises the details. With `stretch`, the darkest
/// gray of the subject becomes black and the palest one white.
fn relight(gray: f32, at: f32, light: &Light, (relief, detail): (f32, f32), stretch: bool) -> f32 {
    let even = light.mean + (at - light.mean) * (1.0 - 0.65 * relief);
    let v = even + (light.relative(gray) - at) * (1.0 + 2.2 * detail);
    let v = if stretch {
        v
    } else {
        light.low + v * light.span
    };
    v + (gray - v) * whiteness(gray)
}

/// 1 for a white background, which stays white or the laser would burn it.
fn whiteness(gray: f32) -> f32 {
    ((gray - 0.95) / 0.04).clamp(0.0, 1.0)
}

/// Gray levels of the picture with its own settings, before brightness.
fn relit(image: &ImageData) -> Option<Vec<f32>> {
    let (relief, detail) = (image.relief as f32, image.detail as f32);
    if relief <= 0.0 && detail <= 0.0 && !image.stretch {
        return None;
    }
    let light = Light::new(&small(image, SMALL));
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let mut out = Vec::with_capacity(image.pixels.len());
    for (y, row) in image.pixels.chunks(w).enumerate() {
        let v = (y as f32 + 0.5) / h as f32;
        for (x, p) in row.iter().enumerate() {
            let gray = f32::from(*p) / 255.0;
            let place = (x as f32 + 0.5) / w as f32;
            let at = light.at(place, v, light.relative(gray));
            out.push(relight(gray, at, &light, (relief, detail), image.stretch));
        }
    }
    Some(out)
}

/// Gray seen through a mask laid on a white sheet.
fn on_white(gray: u8, mask: u8) -> u8 {
    let (gray, mask) = (u32::from(gray), u32::from(mask));
    // At most 255 by construction.
    ((gray * mask + 255 * (255 - mask) + 127) / 255) as u8
}

/// Every setting of the picture applied. 0 burns the most.
pub(crate) fn render(image: &ImageData) -> Vec<u8> {
    let mut out = render_all(image);
    if let Some(mask) = &image.mask {
        for (v, m) in out.iter_mut().zip(mask.iter()) {
            *v = on_white(*v, *m);
        }
    }
    out
}

fn render_all(image: &ImageData) -> Vec<u8> {
    let sharp = image.sharpen as f32;
    let sharp = if image.pixels.len() > MAX_SHARPENED {
        0.0
    } else {
        sharp
    };
    let relit = relit(image);
    if relit.is_none() && sharp <= 0.0 {
        let table: Vec<u8> = (0..=255).map(|g| image.adjust(g)).collect();
        let pixels = image.pixels.iter();
        return pixels.map(|p| table[usize::from(*p)]).collect();
    }
    let gray: Vec<f32> = match relit {
        Some(gray) => gray,
        None => image.pixels.iter().map(|p| f32::from(*p) / 255.0).collect(),
    };
    let mut plane = Plane {
        width: image.width_px as usize,
        height: image.height_px as usize,
        data: gray,
    };
    for (v, p) in plane.data.iter_mut().zip(image.pixels.iter()) {
        *v = image.level(f64::from(*v)) as f32;
        if image.stretch && !image.invert {
            *v += (1.0 - *v) * whiteness(f32::from(*p) / 255.0);
        }
    }
    if sharp > 0.0 {
        // About the size of a burnt dot.
        let px_per_mm = f64::from(image.width_px) / image.width_mm;
        let radius = (0.12 * px_per_mm).round().clamp(1.0, 40.0) as usize;
        let soft = plane.blur(radius);
        let blank = if image.invert { 0.0 } else { 1.0 };
        for (v, s) in plane.data.iter_mut().zip(soft.data) {
            // Nothing is added to the parts that must stay untouched.
            if *v != blank {
                *v += 1.6 * sharp * (*v - s);
            }
        }
    }
    plane
        .data
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhotoStyle {
    /// Light, keeps the wood visible. For portraits.
    Soft,
    #[default]
    Natural,
    /// Deep blacks and strong details.
    Strong,
}

/// What stands out in a picture, to explain the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remark {
    /// A logo or a drawing: two shades, no gradation.
    Drawing,
    Dark,
    Bright,
    /// Everything has nearly the same gray.
    Flat,
    /// Some parts are in the shade and others in full light.
    UnevenLight,
    /// Few details stand out.
    Soft,
    /// Fewer pixels than burnt dots: it will look blurred.
    FewPixels,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub image: ImageData,
    pub remarks: Vec<Remark>,
}

/// Values at `part` of the sorted list, from 0 to 1.
fn level_at(sorted: &[f32], part: f64) -> f32 {
    let last = sorted.len().saturating_sub(1);
    let index = (part * last as f64).round() as usize;
    sorted.get(index.min(last)).copied().unwrap_or(0.5)
}

fn deviation(values: impl Iterator<Item = f32> + Clone) -> f32 {
    let count = values.clone().count().max(1) as f32;
    let mean = values.clone().sum::<f32>() / count;
    (values.map(|v| (v - mean).powi(2)).sum::<f32>() / count).sqrt()
}

/// Settings for this picture. `lightens`: the laser makes the material paler,
/// like slate. `interval_mm`: distance between two burnt lines.
pub fn propose(image: &ImageData, style: PhotoStyle, lightens: bool, interval_mm: f64) -> Proposal {
    let gray = small(image, SMALL);
    let light = Light::new(&gray);
    let points: Vec<(f32, f32)> = gray
        .data
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = ((i % gray.width) as f32 + 0.5) / gray.width as f32;
            let y = ((i / gray.width) as f32 + 0.5) / gray.height as f32;
            (*v, light.at(x, y, light.relative(*v)))
        })
        .collect();
    // A plain white background says nothing about the subject.
    let subject: Vec<(f32, f32)> = points.iter().copied().filter(|p| p.0 < WHITE).collect();
    let subject = if subject.len() * 50 < points.len() {
        points
    } else {
        subject
    };
    let mut out = ImageData {
        brightness: 0.0,
        contrast: 0.0,
        gamma: 1.0,
        relief: 0.0,
        detail: 0.0,
        sharpen: 0.0,
        stretch: false,
        invert: lightens,
        ..image.clone()
    };
    let mut remarks = Vec::new();
    let px_per_mm = f64::from(image.width_px) / image.width_mm;
    if px_per_mm * interval_mm.max(0.01) < 0.6 {
        remarks.push(Remark::FewPixels);
    }
    let mut sorted: Vec<f32> = subject.iter().map(|p| p.0).collect();
    sorted.sort_by(f32::total_cmp);
    let (low, middle, high) = (
        level_at(&sorted, 0.01),
        level_at(&sorted, 0.5),
        level_at(&sorted, 0.99),
    );
    // Counted on the whole picture: the paper of a drawing is part of it.
    let ends = gray
        .data
        .iter()
        .filter(|v| **v < low + 0.12 || **v > 0.88)
        .count();
    if ends as f32 > 0.93 * gray.data.len() as f32 {
        remarks.insert(0, Remark::Drawing);
        out.dither = DitherMode::Threshold;
        return Proposal {
            image: out,
            remarks,
        };
    }
    if middle < 0.3 {
        remarks.push(Remark::Dark);
    } else if middle > 0.72 {
        remarks.push(Remark::Bright);
    }
    if high - low < 0.5 {
        remarks.push(Remark::Flat);
    }
    let uneven = deviation(subject.iter().map(|p| p.1));
    if uneven > 0.26 {
        remarks.push(Remark::UnevenLight);
    }
    let count = subject.len().max(1) as f32;
    let fine = subject
        .iter()
        .map(|p| (light.relative(p.0) - p.1).abs())
        .sum::<f32>()
        / count;
    if fine < 0.015 {
        remarks.push(Remark::Soft);
    }
    // More where it is needed.
    let relief = ((uneven - 0.1) / 0.2).clamp(0.0, 1.0);
    let detail = ((0.035 - fine) / 0.03).clamp(0.1, 1.0);
    let (strength, extra, cut, target): (f32, f32, f64, f32) = match style {
        PhotoStyle::Soft => (0.6, 0.0, 0.003, 0.66),
        PhotoStyle::Natural => (0.8, 0.1, 0.008, 0.58),
        PhotoStyle::Strong => (1.0, 0.25, 0.015, 0.52),
    };
    let relief = (relief * strength).clamp(0.0, 1.0);
    let detail = (detail * 0.6 * strength + extra).clamp(0.0, 1.0);
    let mut lit: Vec<f32> = subject
        .iter()
        .map(|(v, at)| relight(*v, *at, &light, (relief, detail), true))
        .collect();
    lit.sort_by(f32::total_cmp);
    let (black, white) = (level_at(&lit, cut), level_at(&lit, 1.0 - cut));
    // Stretches the grays from black to white. Four times is the limit of the
    // contrast setting.
    let slope = (1.0 / (white - black).max(0.05)).clamp(0.5, 4.0);
    let round = |v: f32| (f64::from(v) * 100.0).round() / 100.0;
    out.stretch = true;
    out.relief = round(relief);
    out.detail = round(detail);
    out.contrast = round(slope.sqrt() - 1.0);
    let slope = (1.0 + out.contrast as f32).powi(2);
    let center = f32::midpoint(black, white);
    out.brightness = round(slope * (0.5 - center));
    // The middle gray goes where the burnt dots leave enough bare material.
    // Between the middle one and the average: a large plain background must
    // not decide alone.
    let average = lit.iter().sum::<f32>() / count;
    let center = f32::midpoint(level_at(&lit, 0.5), average);
    let shown = slope * (center - 0.5) + 0.5 + out.brightness as f32;
    let shown = shown.clamp(0.05, 0.95);
    // Pale parts burn when the material lightens: aim at the other side.
    let target = if lightens { 1.0 - target } else { target };
    // Making a picture darker drowns its shadows: only a little.
    let gamma = (shown.ln() / target.ln()).clamp(0.8, 2.6);
    out.gamma = round(gamma);
    out.sharpen = match style {
        PhotoStyle::Soft => 0.3,
        PhotoStyle::Natural => 0.5,
        PhotoStyle::Strong => 0.75,
    };
    let short_mm = image.width_mm.min(image.height_mm);
    out.dither = match style {
        PhotoStyle::Strong => DitherMode::Stucki,
        // Finer grain where there are few dots.
        _ if short_mm < 40.0 => DitherMode::FloydSteinberg,
        _ => DitherMode::JarvisJudiceNinke,
    };
    Proposal {
        image: out,
        remarks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball lit from the left, with a fine texture, on a chosen background.
    fn scene(low: f32, high: f32, background: f32, shade: f32) -> ImageData {
        let (w, h) = (320, 240);
        let pixels = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let (dx, dy) = ((x - 160.0) / 90.0, (y - 120.0) / 90.0);
                let texture = ((x * 0.9).sin() * (y * 0.7).cos()) * 0.03;
                let v = if dx * dx + dy * dy < 1.0 {
                    let side = (1.0 - dx) / 2.0;
                    low + (high - low) * side + texture
                } else {
                    background
                };
                let v = v * (1.0 - shade * x / w as f32);
                (v.clamp(0.0, 1.0) * 255.0) as u8
            })
            .collect();
        ImageData::new(w, h, 0.25, pixels).unwrap()
    }

    fn mean(pixels: &[u8]) -> f64 {
        pixels.iter().map(|p| f64::from(*p)).sum::<f64>() / pixels.len() as f64 / 255.0
    }

    fn burnt(image: &ImageData) -> f64 {
        1.0 - mean(&image.adjusted_pixels())
    }

    #[test]
    fn blur_keeps_the_average_and_plain_areas() {
        let plane = Plane {
            width: 7,
            height: 5,
            data: vec![0.4; 35],
        };
        for radius in [0, 1, 3, 40] {
            assert!(
                plane
                    .blur(radius)
                    .data
                    .iter()
                    .all(|v| (v - 0.4).abs() < 1e-6)
            );
        }
        let mut dot = plane.clone();
        dot.data = vec![0.0; 35];
        dot.data[17] = 9.0;
        let soft = dot.blur(1);
        assert!((soft.data[17] - 1.0).abs() < 1e-6 && soft.data[0] == 0.0);
        assert_eq!(dot.blur(0).data, dot.data);
    }

    #[test]
    fn dark_and_pale_photos_end_up_alike() {
        let dark = propose(&scene(0.02, 0.3, 0.1, 0.0), PhotoStyle::Natural, false, 0.1);
        let pale = propose(&scene(0.6, 0.95, 0.8, 0.0), PhotoStyle::Natural, false, 0.1);
        assert!(dark.remarks.contains(&Remark::Dark), "{:?}", dark.remarks);
        assert!(pale.remarks.contains(&Remark::Bright), "{:?}", pale.remarks);
        for p in [&dark, &pale] {
            let part = burnt(&p.image);
            assert!((0.25..0.65).contains(&part), "{part} {:?}", p.remarks);
            // The whole range is used.
            let mut out = p.image.adjusted_pixels();
            out.sort_unstable();
            let (low, high) = (out[out.len() / 50], out[out.len() * 49 / 50]);
            assert!(high - low > 150, "{low}..{high}");
        }
        let strong = propose(&scene(0.1, 0.9, 0.5, 0.0), PhotoStyle::Strong, false, 0.1);
        let soft = propose(&scene(0.1, 0.9, 0.5, 0.0), PhotoStyle::Soft, false, 0.1);
        assert!(burnt(&strong.image) > burnt(&soft.image) + 0.05);
    }

    #[test]
    fn the_shaded_side_comes_back() {
        // The right of the picture gets five times less light.
        let image = scene(0.3, 0.9, 0.7, 0.8);
        let found = propose(&image, PhotoStyle::Natural, false, 0.1);
        assert!(found.image.relief > 0.2, "{:?}", found.image.relief);
        let side = |pixels: &[u8], from: usize| {
            let column = |row: &[u8]| mean(&row[from..from + 40]);
            pixels.chunks(320).map(column).sum::<f64>() / 240.0
        };
        let ratio = |pixels: &[u8]| side(pixels, 280) / side(pixels, 0);
        let without = ImageData {
            relief: 0.0,
            ..found.image.clone()
        };
        let (before, after) = (
            ratio(&without.adjusted_pixels()),
            ratio(&found.image.adjusted_pixels()),
        );
        assert!(after > before + 0.1, "{before} {after}");
    }

    #[test]
    fn a_white_background_is_never_burnt() {
        for style in [PhotoStyle::Soft, PhotoStyle::Natural, PhotoStyle::Strong] {
            let found = propose(&scene(0.05, 0.6, 1.0, 0.0), style, false, 0.1);
            let out = found.image.adjusted_pixels();
            assert!(out[..320 * 20].iter().all(|p| *p == 255), "{style:?}");
        }
    }

    #[test]
    fn slate_is_burnt_where_the_picture_is_pale() {
        let image = scene(0.1, 0.9, 0.2, 0.0);
        let found = propose(&image, PhotoStyle::Natural, true, 0.1);
        assert!(found.image.invert);
        let out = found.image.adjusted_pixels();
        let lit = out[120 * 320 + 90];
        let shade = out[120 * 320 + 230];
        assert!(lit < shade, "{lit} {shade}");
    }

    #[test]
    fn a_logo_stays_a_logo() {
        let image = scene(0.0, 0.0, 1.0, 0.0);
        let found = propose(&image, PhotoStyle::Natural, false, 0.1);
        assert_eq!(found.remarks[0], Remark::Drawing);
        assert_eq!(found.image.dither, DitherMode::Threshold);
        assert_eq!(found.image.adjusted_pixels(), *image.pixels);
    }

    #[test]
    fn strange_pictures_do_not_panic() {
        for (w, h, v) in [(1, 1, 0), (1, 500, 255), (700, 1, 128), (3, 2, 7)] {
            let image = ImageData::new(w, h, 0.1, vec![v; (w * h) as usize]).unwrap();
            for style in [PhotoStyle::Soft, PhotoStyle::Strong] {
                let found = propose(&image, style, false, 0.1);
                assert_eq!(found.image.adjusted_pixels().len(), (w * h) as usize);
                assert!(found.image.gamma.is_finite() && found.image.contrast.is_finite());
            }
        }
    }
}
