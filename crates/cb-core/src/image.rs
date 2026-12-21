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
}

impl DitherMode {
    pub const ALL: [DitherMode; 6] = [
        Self::Grayscale,
        Self::Threshold,
        Self::FloydSteinberg,
        Self::JarvisJudiceNinke,
        Self::Stucki,
        Self::Atkinson,
    ];
}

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
}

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
        })
    }

    /// Gray level after the brightness, contrast, gamma and invert settings.
    pub fn adjust(&self, gray: u8) -> u8 {
        let mut v = f64::from(gray) / 255.0;
        v = (v - 0.5) * (1.0 + self.contrast.clamp(-1.0, 1.0)).powi(2) + 0.5;
        v = (v + self.brightness.clamp(-1.0, 1.0)).clamp(0.0, 1.0);
        v = v.powf(1.0 / self.gamma.clamp(0.1, 10.0));
        if self.invert {
            v = 1.0 - v;
        }
        // In range because of the clamps above.
        (v * 255.0).round() as u8
    }

    pub fn adjusted_pixels(&self) -> Vec<u8> {
        let table: Vec<u8> = (0..=255).map(|g| self.adjust(g)).collect();
        self.pixels.iter().map(|p| table[usize::from(*p)]).collect()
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
            data: STANDARD.encode(miniz_oxide::deflate::compress_to_vec(&i.pixels, 6)),
            dither: i.dither,
            invert: i.invert,
            brightness: i.brightness,
            contrast: i.contrast,
            gamma: i.gamma,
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
        let packed = STANDARD.decode(&s.data).map_err(|e| e.to_string())?;
        let pixels = miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, limit)
            .map_err(|e| format!("image data: {e}"))?;
        if pixels.len() != limit {
            return Err("image data does not match its size".into());
        }
        let sizes_ok = [s.width_mm, s.height_mm, s.gamma]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0);
        if !sizes_ok || !s.brightness.is_finite() || !s.contrast.is_finite() {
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
