//! PDF import, and Illustrator files that hold a PDF. The page becomes an SVG
//! drawing first, so both follow the same rules.

use crate::import::Imported;
use crate::{IoError, guarded, svg};
use hayro_svg::hayro_interpret::InterpreterSettings;
use hayro_svg::hayro_syntax::{LoadPdfError, Pdf};
use hayro_svg::{RenderCache, SvgRenderSettings, convert};

/// Reads the first page at its printed size.
pub fn import(data: Vec<u8>) -> Result<Imported, IoError> {
    let read = || {
        let pdf = Pdf::new(data).map_err(|e| match e {
            LoadPdfError::Decryption(_) => IoError::PdfLocked,
            LoadPdfError::Invalid => IoError::Pdf("the file is damaged".into()),
        })?;
        let pages = pdf.pages();
        let page = pages.first().ok_or(IoError::Empty)?;
        let settings = InterpreterSettings::default();
        let look = SvgRenderSettings::default();
        let text = convert(page, &RenderCache::new(), &settings, &look);
        Ok((text, pages.len()))
    };
    let (text, pages) = guarded(read).unwrap_or_else(|e| Err(IoError::Pdf(e)))?;
    let mut out = svg::import_page(text.as_bytes())?;
    for _ in 1..pages {
        out.skip("page");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cb_core::ShapeKind;

    /// A small PDF with one content stream per page.
    fn pdf(pages: &[&str]) -> Vec<u8> {
        let kids: Vec<String> = (0..pages.len())
            .map(|i| format!("{} 0 R", 4 + 2 * i))
            .collect();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            format!(
                "<</Type/Pages/Kids[{}]/Count {}>>",
                kids.join(" "),
                pages.len()
            ),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
        ];
        for (i, content) in pages.iter().enumerate() {
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 288 144]/Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>",
                5 + 2 * i
            ));
            objects.push(format!(
                "<</Length {}>>stream\n{content}\nendstream",
                content.len()
            ));
        }
        let mut out = "%PDF-1.4\n".to_owned();
        let mut places = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            places.push(out.len());
            out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        let table = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for place in places {
            out += &format!("{place:010} 00000 n \n");
        }
        out += &format!(
            "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{table}\n%%EOF",
            objects.len() + 1
        );
        out.into_bytes()
    }

    #[test]
    fn a_page_keeps_its_size_and_place() {
        // A white sheet, a square of one inch in red, and a text.
        let page = "1 1 1 rg 0 0 288 144 re f 1 0 0 RG 72 36 72 72 re S 0 0 1 rg BT /F1 24 Tf 160 60 Td (Hi) Tj ET";
        let out = import(pdf(&[page, "0 0 10 10 re f"])).unwrap();
        assert_eq!(out.skipped, [("page".to_owned(), 1)]);
        let square = out.shapes[0].kind.local_path();
        let b = cb_core::kurbo::Shape::bounding_box(&square);
        for (found, wanted) in [(b.x0, 25.4), (b.y0, 12.7), (b.x1, 50.8), (b.y1, 38.1)] {
            assert!((found - wanted).abs() < 0.01, "{b:?}");
        }
        // The sheet itself is not a drawing, and letters are outlines.
        assert_eq!(out.shapes.len(), 3, "{:?}", out.shapes);
        assert!(
            out.shapes
                .iter()
                .all(|s| matches!(s.kind, ShapeKind::Path { .. }))
        );
        assert_ne!(out.shapes[0].layer, out.shapes[1].layer);
        assert_eq!(out.filled_layers, [out.shapes[1].layer]);
    }

    #[test]
    fn bad_files_are_refused() {
        assert!(matches!(import(b"hello".to_vec()), Err(IoError::Pdf(_))));
        assert!(matches!(import(pdf(&[""])), Err(IoError::Empty)));
        let whole = pdf(&["0 0 10 10 re f"]);
        for cut in (0..whole.len()).step_by(37) {
            // Damaged files give an error or what could be saved.
            let _ = import(whole[..cut].to_vec());
        }
    }
}
