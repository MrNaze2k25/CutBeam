//! Loading PNG, JPG and BMP pictures as grayscale.

use crate::IoError;
use cb_core::ImageData;
use cb_core::units::MM_PER_INCH;
use image::{DynamicImage, ImageDecoder, ImageReader};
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
    let mut decoder = reader.into_decoder().map_err(|e| fail(e.to_string()))?;
    // Phones store photos on their side, with a note that tells how to turn
    // them.
    let turn = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| fail(e.to_string()))?;
    picture.apply_orientation(turn);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A photo taken with the phone upright: the pixels lie on their side.
    #[test]
    fn photos_from_a_phone_are_turned_upright() {
        let mut data = Vec::new();
        let gray =
            image::GrayImage::from_fn(32, 16, |x, _| image::Luma([if x < 16 { 0 } else { 255 }]));
        gray.write_to(&mut Cursor::new(&mut data), image::ImageFormat::Jpeg)
            .unwrap();
        // Orientation 6: a quarter turn to the right.
        let note = [
            0xFF, 0xE1, 0, 34, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1,
            0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0,
        ];
        data.splice(2..2, note);
        let image = decode(&data, 254.0).unwrap();
        assert_eq!((image.width_px, image.height_px), (16, 32));
        // What was at the left is now at the top.
        assert!(image.pixels[8] < 40 && image.pixels[31 * 16 + 8] > 215);
    }
}
