//! Writes `assets/cutbeam.ico`. Run it after a change of the logo:
//! `cargo run -p cb-brand --example make_icon`

use image::codecs::ico::{IcoEncoder, IcoFrame};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut frames = Vec::new();
    for size in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
        let icon = cb_brand::logo::logo_pixels(size);
        frames.push(IcoFrame::as_png(
            &icon.rgba,
            size,
            size,
            image::ExtendedColorType::Rgba8,
        )?);
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/cutbeam.ico");
    IcoEncoder::new(std::fs::File::create(path)?).encode_images(&frames)?;
    Ok(())
}
