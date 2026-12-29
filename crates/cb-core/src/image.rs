//! Grayscale pictures placed on the bed.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Limit that keeps a damaged file from asking for all the memory.
pub const MAX_PIXELS: u64 = 100_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DitherMode {
    /// Power follows the gray level.
    Grayscale,
    Threshold,
    #[default]
    FloydSteinberg,
    JarvisJudiceNinke,
    Stucki,
    Atkinson,
    /// Parallel lines, thicker where the picture is dark.
    Lines,
    /// The same, with waves.
    Waves,
    /// A single line that turns around the middle.
    Spiral,
    /// Lines that cross in the shadows, like an old print.
    Hatching,
}

impl DitherMode {
    pub const ALL: [DitherMode; 10] = [
        Self::Grayscale,
        Self::Threshold,
        Self::FloydSteinberg,
        Self::JarvisJudiceNinke,
        Self::Stucki,
        Self::Atkinson,
        Self::Lines,
        Self::Waves,
        Self::Spiral,
        Self::Hatching,
    ];

    /// True when the picture is drawn with lines and not with dots.
    pub fn has_lines(self) -> bool {
        matches!(
            self,
            Self::Lines | Self::Waves | Self::Spiral | Self::Hatching
        )
    }
}

/// Usual distance between two lines, when a picture is drawn with lines.
pub const LINE_MM: f64 = 0.8;

/// Row-major 8-bit pixels, first row at the top, 0 is black.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredImage", into = "StoredImage")]
pub struct ImageData {
    pub width_px: u32,
    pub height_px: u32,
    pub width_mm: f64,
    pub height_mm: f64,
    pub pixels: Arc<Vec<u8>>,
    pub dither: DitherMode,
    pub invert: bool,
    /// Between -1 and 1.
    pub brightness: f64,
    /// Between -1 and 1.
    pub contrast: f64,
    pub gamma: f64,
    /// Uses the whole range from black to white, whatever the light was.
    pub stretch: bool,
    /// Evens out light and shade, from 0 to 1.
    pub relief: f64,
    /// Raises the small details, from 0 to 1.
    pub detail: f64,
    /// Makes edges crisp, from 0 to 1.
    pub sharpen: f64,
    /// Distance between the lines of a picture drawn with lines.
    pub line_mm: f64,
    /// Their direction, counterclockwise from the horizontal.
    pub line_angle_deg: f64,
    /// Same size as `pixels`: 255 is kept, 0 is never burnt.
    pub mask: Option<Arc<Vec<u8>>>,
}

/// Every setting of a picture, to know whether two of them look the same.
type Look = ([f64; 6], (bool, bool), Option<usize>);

impl ImageData {
    /// `None` when the size is zero, too large, or does not match `pixels`.
    pub fn new(width_px: u32, height_px: u32, mm_per_px: f64, pixels: Vec<u8>) -> Option<Self> {
        let count = u64::from(width_px) * u64::from(height_px);
        let valid = count > 0
            && count <= MAX_PIXELS
            && u64::try_from(pixels.len()).ok() == Some(count)
            && mm_per_px.is_finite()
            && mm_per_px > 0.0;
        valid.then(|| Self {
            width_px,
            height_px,
            width_mm: f64::from(width_px) * mm_per_px,
            height_mm: f64::from(height_px) * mm_per_px,
            pixels: Arc::new(pixels),
            dither: DitherMode::default(),
            invert: false,
            brightness: 0.0,
            contrast: 0.0,
            gamma: 1.0,
            stretch: false,
            relief: 0.0,
            detail: 0.0,
            sharpen: 0.0,
            line_mm: LINE_MM,
            line_angle_deg: 0.0,
            mask: None,
        })
    }

    /// Replaces the mask. One of another size is refused.
    pub fn set_mask(&mut self, mask: Option<Vec<u8>>) -> bool {
        let fits = mask.as_ref().is_none_or(|m| m.len() == self.pixels.len());
        if fits {
            // A mask that keeps everything is none.
            self.mask = mask.filter(|m| m.iter().any(|v| *v < 255)).map(Arc::new);
        }
        fits
    }

    /// Settings of the light, without the ones of the lines.
    fn look(&self) -> Look {
        (
            [
                self.brightness,
                self.contrast,
                self.gamma,
                self.relief,
                self.detail,
                self.sharpen,
            ],
            (self.invert, self.stretch),
            self.mask_id(),
        )
    }

    /// Changes with the mask.
    pub fn mask_id(&self) -> Option<usize> {
        self.mask.as_ref().map(|m| Arc::as_ptr(m).addr())
    }

    /// Gray level after the brightness, contrast, gamma and invert settings.
    pub fn adjust(&self, gray: u8) -> u8 {
        // In range because of the clamps of `level`.
        (self.level(f64::from(gray) / 255.0) * 255.0).round() as u8
    }

    /// The same between 0 and 1.
    pub(crate) fn level(&self, gray: f64) -> f64 {
        let mut v = gray;
        v = (v - 0.5) * (1.0 + self.contrast.clamp(-1.0, 1.0)).powi(2) + 0.5;
        v = (v + self.brightness.clamp(-1.0, 1.0)).clamp(0.0, 1.0);
        v = v.powf(1.0 / self.gamma.clamp(0.1, 10.0));
        if self.invert {
            v = 1.0 - v;
        }
        v
    }

    /// True when both show the same picture on the bed.
    pub fn looks_like(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.pixels, &other.pixels) && self.look() == other.look()
    }

    /// Smaller copy with the same settings, at most `side` pixels wide or
    /// high.
    pub fn reduced(&self, side: u32) -> Self {
        let step = self.width_px.max(self.height_px).div_ceil(side.max(1));
        if step <= 1 {
            return self.clone();
        }
        let (w, h) = (self.width_px, self.height_px);
        let shrink = |from: &[u8]| -> Vec<u8> {
            (0..h)
                .step_by(step as usize)
                .flat_map(|y| (0..w).step_by(step as usize).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let (mut sum, mut count) = (0u32, 0u32);
                    // A few points are enough to avoid jagged lines.
                    let skip = step.div_ceil(4);
                    for j in (y..(y + step).min(h)).step_by(skip as usize) {
                        for i in (x..(x + step).min(w)).step_by(skip as usize) {
                            let at = j as usize * w as usize + i as usize;
                            sum += from.get(at).map_or(255, |p| u32::from(*p));
                            count += 1;
                        }
                    }
                    // An average of bytes is a byte.
                    (sum / count.max(1)) as u8
                })
                .collect()
        };
        Self {
            width_px: w.div_ceil(step),
            height_px: h.div_ceil(step),
            pixels: Arc::new(shrink(&self.pixels)),
            mask: self.mask.as_ref().map(|m| Arc::new(shrink(m))),
            ..self.clone()
        }
    }

    pub fn adjusted_pixels(&self) -> Vec<u8> {
        crate::photo::render(self)
    }
}

#[derive(Serialize, Deserialize)]
struct StoredImage {
    width_px: u32,
    height_px: u32,
    width_mm: f64,
    height_mm: f64,
    /// Deflated pixels in base64.
    data: String,
    #[serde(default)]
    dither: DitherMode,
    #[serde(default)]
    invert: bool,
    #[serde(default)]
    brightness: f64,
    #[serde(default)]
    contrast: f64,
    #[serde(default = "one")]
    gamma: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stretch: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    relief: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    detail: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    sharpen: f64,
    #[serde(default = "line_mm", skip_serializing_if = "is_line_mm")]
    line_mm: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    line_angle_deg: f64,
    /// Deflated in base64, like `data`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mask: Option<String>,
}

fn line_mm() -> f64 {
    LINE_MM
}

fn is_line_mm(v: &f64) -> bool {
    *v == LINE_MM
}

fn pack(bytes: &[u8]) -> String {
    STANDARD.encode(miniz_oxide::deflate::compress_to_vec(bytes, 6))
}

/// Exactly `size` bytes, or an error.
fn unpack(text: &str, size: usize) -> Result<Vec<u8>, String> {
    let packed = STANDARD.decode(text).map_err(|e| e.to_string())?;
    let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, size)
        .map_err(|e| format!("image data: {e}"))?;
    if bytes.len() == size {
        Ok(bytes)
    } else {
        Err("image data does not match its size".into())
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn one() -> f64 {
    1.0
}

impl From<ImageData> for StoredImage {
    fn from(i: ImageData) -> Self {
        Self {
            width_px: i.width_px,
            height_px: i.height_px,
            width_mm: i.width_mm,
            height_mm: i.height_mm,
            data: pack(&i.pixels),
            dither: i.dither,
            invert: i.invert,
            brightness: i.brightness,
            contrast: i.contrast,
            gamma: i.gamma,
            stretch: i.stretch,
            relief: i.relief,
            detail: i.detail,
            sharpen: i.sharpen,
            line_mm: i.line_mm,
            line_angle_deg: i.line_angle_deg,
            mask: i.mask.map(|m| pack(&m)),
        }
    }
}

impl TryFrom<StoredImage> for ImageData {
    type Error = String;

    fn try_from(s: StoredImage) -> Result<Self, String> {
        let count = u64::from(s.width_px) * u64::from(s.height_px);
        if count == 0 || count > MAX_PIXELS {
            return Err(format!("image size {}x{} px", s.width_px, s.height_px));
        }
        let limit = usize::try_from(count).map_err(|e| e.to_string())?;
        let pixels = unpack(&s.data, limit)?;
        let mask = s.mask.map(|m| unpack(&m, limit)).transpose()?;
        let sizes_ok = [s.width_mm, s.height_mm, s.gamma, s.line_mm]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0);
        let looks = [
            s.brightness,
            s.contrast,
            s.relief,
            s.detail,
            s.sharpen,
            s.line_angle_deg,
        ];
        if !sizes_ok || !looks.iter().all(|v| v.is_finite()) {
            return Err("image settings are not valid numbers".into());
        }
        Ok(Self {
            width_px: s.width_px,
            height_px: s.height_px,
            width_mm: s.width_mm,
            height_mm: s.height_mm,
            pixels: Arc::new(pixels),
            dither: s.dither,
            invert: s.invert,
            brightness: s.brightness,
            contrast: s.contrast,
            gamma: s.gamma,
            stretch: s.stretch,
            relief: s.relief.clamp(0.0, 1.0),
            detail: s.detail.clamp(0.0, 1.0),
            sharpen: s.sharpen.clamp(0.0, 1.0),
            line_mm: s.line_mm,
            line_angle_deg: s.line_angle_deg,
            mask: mask.map(Arc::new),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_damaged_data() {
        let image = ImageData::new(4, 2, 0.5, vec![0, 10, 20, 30, 40, 50, 60, 255]).unwrap();
        assert_eq!((image.width_mm, image.height_mm), (2.0, 1.0));
        let json = serde_json::to_string(&image).unwrap();
        assert_eq!(serde_json::from_str::<ImageData>(&json).unwrap(), image);
        let wrong_size = json.replace("\"width_px\":4", "\"width_px\":5");
        assert!(serde_json::from_str::<ImageData>(&wrong_size).is_err());
        assert!(ImageData::new(0, 2, 1.0, vec![]).is_none());
        assert!(ImageData::new(2, 2, 1.0, vec![0; 3]).is_none());
    }

    #[test]
    fn a_mask_is_kept_and_never_burnt() {
        let mut image = ImageData::new(4, 2, 0.5, vec![0; 8]).unwrap();
        assert!(!image.set_mask(Some(vec![0; 7])));
        assert!(image.set_mask(Some(vec![255; 8])) && image.mask.is_none());
        assert!(image.set_mask(Some(vec![0, 255, 255, 255, 0, 255, 128, 255])));
        let json = serde_json::to_string(&image).unwrap();
        assert_eq!(serde_json::from_str::<ImageData>(&json).unwrap(), image);
        assert_eq!(image.adjusted_pixels(), [255, 0, 0, 0, 255, 0, 127, 0]);
        // Slate is burnt where the picture is pale, but never out of the mask.
        image.invert = true;
        image.pixels = Arc::new(vec![255; 8]);
        assert_eq!(image.adjusted_pixels(), [255, 0, 0, 0, 255, 0, 127, 0]);
        for changed in [
            ImageData {
                stretch: true,
                ..image.clone()
            },
            ImageData {
                sharpen: 1.0,
                ..image.clone()
            },
        ] {
            let pixels = changed.adjusted_pixels();
            assert_eq!((pixels[0], pixels[4]), (255, 255));
        }
        assert_eq!(image.reduced(2).mask.unwrap().len(), 2);
    }

    #[test]
    fn adjustments() {
        let mut image = ImageData::new(1, 1, 1.0, vec![0]).unwrap();
        assert_eq!(
            (image.adjust(0), image.adjust(128), image.adjust(255)),
            (0, 128, 255)
        );
        image.invert = true;
        assert_eq!((image.adjust(0), image.adjust(255)), (255, 0));
    }
}
