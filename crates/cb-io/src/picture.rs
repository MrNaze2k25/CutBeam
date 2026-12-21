//! Loading PNG, JPG and BMP pictures as grayscale.

use crate::IoError;
use cb_core::ImageData;
use cb_core::units::MM_PER_INCH;
use image::ImageReader;
use std::io::Cursor;

/// Decodes a picture. Transparent areas become white, so they are not engraved.
pub fn decode(data: &[u8], dpi: f64) -> Result<ImageData, IoError> {
    let fail = |e: String| IoError::Picture(e);
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(fail("the resolution must be a positive number".into()));
    }
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| fail(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(30_000);
    limits.max_alloc = Some(1024 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().map_err(|e| fail(e.to_string()))?;
    let gray = picture.to_luma_alpha8();
    let (width, height) = gray.dimensions();
    let pixels = gray
        .pixels()
        .map(|p| {
            let [luma, alpha] = p.0.map(u32::from);
            // At most 255 by construction.
            ((luma * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        })
        .collect();
    ImageData::new(width, height, MM_PER_INCH / dpi, pixels)
        .ok_or_else(|| fail(format!("size {width}x{height} px")))
}

pub(crate) fn encode_png(image: &ImageData) -> Result<Vec<u8>, IoError> {
    let mut out = Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut out,
        &image.adjusted_pixels(),
        image.width_px,
        image.height_px,
        image::ExtendedColorType::L8,
        image::ImageFormat::Png,
    )
    .map_err(|e| IoError::Picture(e.to_string()))?;
    Ok(out.into_inner())
}
