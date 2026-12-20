//! Typesetting: lays out paragraphs of styled text into pages and writes them
//! as a PDF with embedded, subset fonts, so the text stays real text.
//!
//! The input is format-neutral ([`model`]); `docx` builds it from Word files.

mod error;
pub mod font;
mod layout;
pub mod model;
mod pdf;
#[cfg(test)]
mod test_util;

pub use error::Error;
pub use layout::{layout, Fonts, Layout};

use font::FaceId;
use model::{Block, Document, Inline};
use std::collections::BTreeSet;

/// The font files a document needs, as (face, extended) pairs: the
/// `extended` file of a face adds Greek, Cyrillic and Vietnamese. Pass the
/// fonts to [`render`] in this order.
pub fn fonts_needed(document: &Document) -> Vec<(FaceId, bool)> {
    let mut basic = BTreeSet::new();
    let mut extended = BTreeSet::new();
    let paragraphs = document
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .map(|Block::Paragraph(p)| p);
    for paragraph in paragraphs {
        basic.insert(paragraph.mark.face);
        for inline in &paragraph.inlines {
            let (text, style) = match inline {
                Inline::Text(text, style) => (text.as_str(), style),
                Inline::Tab(style) => ("", style),
                Inline::LineBreak | Inline::PageBreak => continue,
            };
            basic.insert(style.face);
            for ch in text.chars() {
                let (face, ext) = style.face.file_for(ch);
                if ext {
                    extended.insert(face)
                } else {
                    basic.insert(face)
                };
            }
        }
    }
    let mut faces: Vec<(FaceId, bool)> = basic.difference(&extended).map(|&f| (f, false)).collect();
    faces.extend(extended.iter().map(|&f| (f, true)));
    faces.sort();
    faces
}

/// What [`render`] made.
#[derive(Debug)]
pub struct Rendered {
    pub pdf: Vec<u8>,
    pub pages: usize,
    /// Characters none of the fonts has, drawn as empty boxes.
    pub missing_glyphs: usize,
}

/// Typeset a document with the fonts from [`fonts_needed`], in that order.
pub fn render(document: &Document, fonts: &[&[u8]]) -> Result<Rendered, Error> {
    let mut loaded = Fonts::default();
    let needed = fonts_needed(document);
    for (i, &(face, extended)) in needed.iter().enumerate() {
        let name = face.file_name(extended);
        let data = fonts
            .get(i)
            .ok_or_else(|| Error::MissingFont(name.clone()))?;
        loaded.insert(face, font::Font::parse(data).ok_or(Error::BadFont(name))?);
    }
    let laid = layout(document, &loaded);
    let pdf = pdf::write(&laid, &loaded, document.title.as_deref())?;
    Ok(Rendered {
        pdf,
        pages: laid.pages.len(),
        missing_glyphs: laid.missing,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::model::{Paragraph, ParagraphStyle};
    use crate::test_util::{body, document, fonts_for, paragraph, run_on_pdf};

    #[test]
    fn writes_a_valid_pdf_with_extractable_text() {
        let mut bold = body();
        bold.face.bold = true;
        let mut doc = document(vec![
            paragraph(
                "Quarterly report: naïve café — ½ “quoted”",
                ParagraphStyle::default(),
            ),
            Paragraph {
                style: ParagraphStyle::default(),
                inlines: vec![
                    Inline::Text("Bold words ".into(), bold),
                    Inline::Text("Ελληνικά и кириллица".into(), body()),
                ],
                mark: body(),
            },
        ]);
        doc.title = Some("Report".into());
        let fonts = fonts_for(&doc);
        assert_eq!(fonts_needed(&doc).len(), 2, "bold basic + regular extended");
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        let out = render(&doc, &refs).unwrap();
        assert_eq!((out.pages, out.missing_glyphs), (1, 0));
        run_on_pdf("qpdf", &["--check"], &out.pdf);
        if let Some(text) = run_on_pdf("pdftotext", &["-layout"], &out.pdf) {
            assert!(
                text.contains("Quarterly report: naïve café — ½ “quoted”"),
                "{text}"
            );
            assert!(text.contains("Bold words Ελληνικά и кириллица"), "{text}");
        }
        // Subsets, not whole fonts.
        assert!(out.pdf.len() < 60_000, "{} bytes", out.pdf.len());
    }

    #[test]
    fn asks_for_the_fallback_face_for_text_caladea_lacks() {
        let mut serif = body();
        serif.face.family = font::Family::Caladea;
        let doc = document(vec![Paragraph {
            style: ParagraphStyle::default(),
            inlines: vec![Inline::Text("Text ● and λ".into(), serif)],
            mark: body(),
        }]);
        let names: Vec<String> = fonts_needed(&doc)
            .iter()
            .map(|(f, e)| f.file_name(*e))
            .collect();
        // Liberation Serif draws ● and λ: its extended file covers both.
        assert_eq!(
            names,
            [
                "carlito-regular",
                "caladea-regular",
                "liberation-serif-regular-ext"
            ]
        );
    }

    #[test]
    fn reports_missing_fonts() {
        let doc = document(vec![paragraph("x", ParagraphStyle::default())]);
        assert_eq!(
            render(&doc, &[]).unwrap_err(),
            Error::MissingFont("carlito-regular".into())
        );
        assert_eq!(
            render(&doc, &[b"junk"]).unwrap_err(),
            Error::BadFont("carlito-regular".into())
        );
    }
}
