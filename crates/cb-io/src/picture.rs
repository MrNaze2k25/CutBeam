//! Loading PNG, JPG, BMP, WebP and HEIC pictures as grayscale.

use crate::{IoError, guarded};
use cb_core::ImageData;
use cb_core::cutout::Tint;
use cb_core::units::MM_PER_INCH;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::io::Cursor;

/// Decodes a picture. Transparent areas become white, so they are not engraved.
pub fn decode(data: &[u8], dpi: f64) -> Result<ImageData, IoError> {
    decode_with_colors(data, dpi).map(|(image, _)| image)
}

/// Photos of a phone: `ftyp` then the name of one of the variants.
fn is_heic(data: &[u8]) -> bool {
    let brand = data.get(8..12);
    data.get(4..8) == Some(b"ftyp")
        && [b"heic", b"heix", b"heim", b"heis", b"mif1", b"msf1"]
            .iter()
            .any(|b| brand == Some(&b[..]))
}

fn read_heic(data: &[u8]) -> Result<DynamicImage, String> {
    let options = heic_rs::DecodeOptions {
        layout: heic_rs::PixelLayout::Rgba8,
        max_pixels: Some(cb_core::image::MAX_PIXELS),
        ..heic_rs::DecodeOptions::default()
    };
    // The way the phone was held is already applied.
    let image = heic_rs::decode(data, &options).map_err(|e| e.to_string())?;
    image::RgbaImage::from_raw(image.width, image.height, image.data)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "size of the picture".to_owned())
}

/// The same, with a small copy in colour when there are colours.
pub fn decode_with_colors(data: &[u8], dpi: f64) -> Result<(ImageData, Option<Tint>), IoError> {
    let fail = |e: String| IoError::Picture(e);
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(fail("the resolution must be a positive number".into()));
    }
    let picture = if is_heic(data) {
        guarded(|| read_heic(data)).and_then(|r| r).map_err(fail)?
    } else {
        read(data)?
    };
    let image = to_gray(&picture, dpi)?;
    let tint = picture.color().has_color().then(|| {
        let mut rgba = picture.into_rgba8();
        for p in rgba.pixels_mut() {
            let alpha = u32::from(p.0[3]);
            for v in &mut p.0[..3] {
                // At most 255 by construction.
                *v = ((u32::from(*v) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
            }
        }
        let rgb = DynamicImage::ImageRgba8(rgba).into_rgb8();
        Tint::new(rgb.width() as usize, rgb.height() as usize, rgb.as_raw())
    });
    Ok((image, tint.flatten()))
}

fn read(data: &[u8]) -> Result<DynamicImage, IoError> {
    let fail = |e: String| IoError::Picture(e);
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
    Ok(picture)
}

fn to_gray(picture: &DynamicImage, dpi: f64) -> Result<ImageData, IoError> {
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
        .ok_or_else(|| IoError::Picture(format!("size {width}x{height} px")))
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

    /// Red at the left, white at the right.
    fn flag() -> image::RgbImage {
        image::RgbImage::from_fn(64, 48, |x, _| {
            image::Rgb(if x < 32 { [200, 0, 0] } else { [255; 3] })
        })
    }

    fn check_flag(data: &[u8]) {
        let (image, tint) = decode_with_colors(data, 254.0).unwrap();
        assert_eq!((image.width_px, image.height_px), (64, 48));
        assert!(
            image.pixels[5] < 90 && image.pixels[60] > 250,
            "{:?}",
            image.pixels[5]
        );
        let first = tint.unwrap().bytes().next().unwrap();
        assert!(first[0] > 180 && first[1] < 20, "{first:?}");
    }

    #[test]
    fn webp_pictures_open() {
        let mut data = Vec::new();
        flag()
            .write_to(&mut Cursor::new(&mut data), image::ImageFormat::WebP)
            .unwrap();
        check_flag(&data);
    }

    #[test]
    fn heic_photos_open() {
        let image = heic_rs::Image {
            data: flag().into_raw(),
            width: 64,
            height: 48,
            layout: heic_rs::PixelLayout::Rgb8,
        };
        for options in [
            heic_rs::EncodeOptions::lossless(),
            heic_rs::EncodeOptions::lossy(90),
        ] {
            let data = heic_rs::encode(&image, &options).unwrap();
            check_flag(&data);
            for cut in (0..data.len()).step_by(23) {
                assert!(decode(&data[..cut], 254.0).is_err());
            }
            let mut damaged = data.clone();
            for i in (20..data.len()).step_by(41) {
                damaged[i] ^= 0x5A;
                // An error or a strange picture, never a crash.
                let _ = decode(&damaged, 254.0);
            }
        }
    }
}
