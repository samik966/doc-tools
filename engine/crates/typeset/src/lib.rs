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
use model::{Document, FieldKind, Inline, NumberFormat};
use std::collections::BTreeSet;

/// The font files a document needs, as (face, extended) pairs: the
/// `extended` file of a face adds Greek, Cyrillic and Vietnamese. Pass the
/// fonts to [`render`] in this order.
pub fn fonts_needed(document: &Document) -> Vec<(FaceId, bool)> {
    let mut basic = BTreeSet::new();
    let mut extended = BTreeSet::new();
    // Page numbers in the Russian alphabet need the extended file.
    let cyrillic = |f: Option<NumberFormat>| {
        matches!(
            f,
            Some(NumberFormat::RussianLower | NumberFormat::RussianUpper)
        )
    };
    let pages = document
        .sections
        .iter()
        .any(|s| cyrillic(Some(s.numbering.format)));
    for paragraph in document.paragraphs() {
        basic.insert(paragraph.mark.face);
        for inline in &paragraph.inlines {
            let (text, style) = match inline {
                Inline::Text(text, style) | Inline::Note(_, text, style) => (text.as_str(), style),
                Inline::Tab(style) => ("", style),
                // Digits and Latin letters (roman numerals, words): the
                // basic file, unless a page number is in Russian letters.
                Inline::Field(field, style) => {
                    let section = field.kind == FieldKind::Page && field.format.is_none();
                    let russian = cyrillic(field.format) || (section && pages);
                    (if russian { "\u{430}" } else { "" }, style)
                }
                Inline::Picture(_, style) => ("", style),
                Inline::LineBreak | Inline::PageBreak | Inline::Float(..) => continue,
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
    /// Pictures left out: their images are in a format PDF can't hold.
    pub missing_images: usize,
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
    let (pdf, missing_images) = pdf::write(
        &laid,
        &loaded,
        document.title.as_deref(),
        &document.links,
        &document.images,
    )?;
    Ok(Rendered {
        pdf,
        pages: laid.pages.len(),
        missing_glyphs: laid.missing,
        missing_images,
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;
    use crate::model::{Block, Paragraph, ParagraphStyle};
    use crate::test_util::{body, document, fonts_for, paragraph, run_on_pdf};

    #[test]
    fn loads_cyrillic_for_page_numbers_in_russian_letters() {
        use crate::model::{Field, FieldKind, NumberFormat};
        let mut doc = document(vec![Paragraph {
            style: ParagraphStyle::default(),
            inlines: vec![Inline::Field(
                Field {
                    kind: FieldKind::Page,
                    format: None,
                },
                body(),
            )],
            mark: body(),
            outline: None,
            anchors: Vec::new(),
        }]);
        doc.sections[0].numbering.format = NumberFormat::RussianLower;
        assert_eq!(fonts_needed(&doc), [(body().face, true)]);
        let fonts = fonts_for(&doc);
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        assert_eq!(render(&doc, &refs).unwrap().missing_glyphs, 0);
    }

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
                outline: None,
                anchors: Vec::new(),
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
            outline: None,
            anchors: Vec::new(),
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

    fn fixture(name: &str) -> Vec<u8> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures")
            .join(name);
        std::fs::read(path).unwrap()
    }

    #[test]
    fn writes_each_image_once_and_counts_those_pdf_cant_hold() {
        use crate::model::{HFrom, ImageData, Offset, Picture, Position, Sides, VFrom};
        let picture = |image| Picture {
            image,
            width: 40.0,
            height: 20.0,
            crop: Sides::default(),
        };
        let cropped = Picture {
            crop: Sides {
                left: 0.25,
                ..Sides::default()
            },
            ..picture(0)
        };
        let corner = Position {
            x: Offset::End,
            x_from: HFrom::Page,
            y: Offset::At(10.0),
            y_from: VFrom::Page,
            behind: true,
            wrap: None,
        };
        let mut doc = document(vec![Paragraph {
            style: ParagraphStyle::default(),
            inlines: vec![
                Inline::Text("Logo ".into(), body()),
                Inline::Picture(picture(0), body()),
                Inline::Picture(cropped, body()),
                Inline::Picture(picture(1), body()),
                Inline::Picture(picture(1), body()),
                Inline::Float(picture(0), corner, None),
            ],
            mark: body(),
            outline: None,
            anchors: Vec::new(),
        }]);
        doc.images = vec![
            ImageData::Encoded(fixture("gray.jpg")),
            ImageData::Encoded(fixture("rgba.png")),
        ];
        let fonts = fonts_for(&doc);
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        let out = render(&doc, &refs).unwrap();
        assert_eq!(out.missing_images, 1, "the PNG with alpha, drawn twice");
        run_on_pdf("qpdf", &["--check"], &out.pdf);
        let jpeg = fixture("gray.jpg");
        let copies = out
            .pdf
            .windows(jpeg.len())
            .filter(|w| *w == jpeg.as_slice())
            .count();
        assert_eq!(copies, 1);
        let text = String::from_utf8_lossy(&out.pdf);
        assert_eq!(text.matches("/Im0 Do").count(), 3);
        assert!(!text.contains("/Im1"));
        // The float is drawn first, behind the text, at the page's right edge.
        let first = text.find("/Im0 Do").unwrap();
        assert!(
            text[..first].contains("40 0 0 20 572 762 cm"),
            "{}",
            &text[..first]
        );
        // The crop clips a box 40 wide out of an image scaled to 53.3.
        assert!(text.contains("53.333"), "{text}");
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

    #[test]
    fn writes_links_page_numbers_and_an_outline() {
        use crate::model::{Field, FieldKind, Link};
        let link = |i| {
            let mut style = body();
            style.link = Some(i);
            style
        };
        let mut heading = paragraph("Chapter one", ParagraphStyle::default());
        heading.outline = Some(0);
        heading.anchors = vec!["one".into()];
        let mut sub = paragraph("Part a", ParagraphStyle::default());
        sub.outline = Some(1);
        let mut doc = document(vec![
            heading,
            sub,
            Paragraph {
                inlines: vec![
                    Inline::Text("web ".into(), link(0)),
                    Inline::Text("mail ".into(), link(1)),
                    Inline::Text("script ".into(), link(2)),
                    Inline::Text("back".into(), link(3)),
                ],
                ..paragraph("", ParagraphStyle::default())
            },
        ]);
        doc.links = vec![
            Link::Uri("https://exämple.com/a b".into()),
            Link::Uri("mailto:a@example.com".into()),
            Link::Uri("JavaScript:alert(1)".into()),
            Link::Anchor("one".into()),
        ];
        doc.sections[0].footers.default = vec![Block::Paragraph(Paragraph {
            inlines: vec![
                Inline::Text("Page ".into(), body()),
                Inline::Field(
                    Field {
                        kind: FieldKind::Page,
                        format: None,
                    },
                    body(),
                ),
                Inline::Text(" of ".into(), body()),
                Inline::Field(
                    Field {
                        kind: FieldKind::Pages,
                        format: None,
                    },
                    body(),
                ),
            ],
            ..paragraph("", ParagraphStyle::default())
        })]
        .into();
        let fonts = fonts_for(&doc);
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        let out = render(&doc, &refs).unwrap();
        run_on_pdf("qpdf", &["--check"], &out.pdf);
        let raw = String::from_utf8_lossy(&out.pdf);
        assert!(
            raw.contains("(https://ex%C3%A4mple.com/a%20b)"),
            "web link in ASCII"
        );
        assert!(raw.contains("(mailto:a@example.com)"), "mail link");
        assert!(!raw.contains("JavaScript"), "other schemes are dropped");
        assert_eq!(raw.matches("/Subtype /Link").count(), 3);
        assert!(raw.contains("/UseOutlines"));
        assert_eq!(raw.matches("/Title").count(), 2, "two outline items");
        if let Some(text) = run_on_pdf("pdftotext", &[], &out.pdf) {
            assert!(text.contains("Page 1 of 1"), "{text}");
        }
    }
}
