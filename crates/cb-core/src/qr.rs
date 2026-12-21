//! QR codes as vector outlines.

use crate::geom::{FillRule, Polyline, Region, polylines_to_bezpath};
use kurbo::{BezPath, Point};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QrError {
    #[error("the QR code text is empty")]
    Empty,
    #[error("the QR code size must be a positive number")]
    Size,
    #[error("the text does not fit in a QR code: {0}")]
    Encode(String),
}

/// Centered square of `size_mm`. Touching dark modules are merged, so the path
/// is ready for a fill layer.
pub fn qr_path(text: &str, size_mm: f64) -> Result<BezPath, QrError> {
    if text.is_empty() {
        return Err(QrError::Empty);
    }
    if !(size_mm.is_finite() && size_mm > 0.0) {
        return Err(QrError::Size);
    }
    let code = qrcode::QrCode::new(text).map_err(|e| QrError::Encode(e.to_string()))?;
    let width = code.width();
    let dark: Vec<bool> = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    let module = size_mm / width as f64;
    let at = |col: usize, row: usize| {
        Point::new(
            col as f64 * module - size_mm / 2.0,
            size_mm / 2.0 - row as f64 * module,
        )
    };
    let mut boxes = Vec::new();
    for (row, cells) in dark.chunks(width).enumerate() {
        let mut col = 0;
        while col < width {
            if !cells[col] {
                col += 1;
                continue;
            }
            let start = col;
            while col < width && cells[col] {
                col += 1;
            }
            boxes.push(Polyline::closed(vec![
                at(start, row),
                at(start, row + 1),
                at(col, row + 1),
                at(col, row),
            ]));
        }
    }
    let merged = Region::from_polylines(&boxes, FillRule::NonZero);
    Ok(if merged.is_empty() {
        polylines_to_bezpath(&boxes)
    } else {
        merged.to_bezpath()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Shape;

    #[test]
    fn code_has_the_requested_size() {
        let path = qr_path("https://example.org", 30.0).unwrap();
        let bounds = path.bounding_box();
        assert!((bounds.width() - 30.0).abs() < 1e-3 && (bounds.height() - 30.0).abs() < 1e-3);
        assert_eq!(qr_path("", 30.0), Err(QrError::Empty));
        assert_eq!(qr_path("a", f64::NAN), Err(QrError::Size));
        assert!(qr_path(&"x".repeat(5000), 30.0).is_err());
    }
}
