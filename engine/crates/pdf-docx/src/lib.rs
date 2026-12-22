//! PDF to Word (ADR 0010): reads the text and lines a PDF shows, rebuilds
//! its paragraphs, lists and tables in reading order, and writes them as a
//! Word document.
//!
//! ```text
//! text     content streams → characters, and the lines and boxes drawn
//! table    lines and boxes → table grids with merged cells
//! reflow   characters → lines → tables, XY-cut reading order → paragraphs,
//!          lists, headings
//! write    paragraphs, tables, lists → WordprocessingML parts
//! ```

mod cmap;
mod encoding;
mod font;
mod image;
mod reflow;
mod table;
mod text;
mod write;

use hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use std::fmt;

/// Every way a conversion can fail, with a stable code for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidPdf,
    PasswordRequired,
    UnsupportedEncryption,
    /// More text, or more drawing of it, than a conversion reads
    /// (`text::MAX_WORK`).
    TooLarge,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidPdf => "invalid_pdf",
            Self::PasswordRequired => "password_required",
            Self::UnsupportedEncryption => "unsupported_encryption",
            Self::TooLarge => "too_large",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPdf => "This file isn't a valid PDF or is too damaged to read.",
            Self::PasswordRequired => {
                "This PDF is password-protected. Unlock it first, then try again."
            }
            Self::UnsupportedEncryption => "This PDF uses encryption that can't be read here.",
            Self::TooLarge => {
                "This PDF holds more text than can be converted at once. Split it first."
            }
        })
    }
}

/// What the conversion couldn't carry over.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub pages: usize,
    /// Pages that are a picture without text: scans, which need OCR.
    pub scanned: usize,
    /// Characters whose font doesn't say what they are.
    pub unknown: usize,
    /// Characters not upright on the page, left out.
    pub turned: usize,
    /// Pictures left out: in a form Word can't show, turned, or past the
    /// memory pictures may take.
    pub pictures: usize,
}

/// A Word document's parts: each name in the package and its contents.
pub struct Converted {
    pub parts: Vec<(String, Vec<u8>)>,
    pub report: Report,
}

/// Convert the PDF `data` to the parts of a Word document.
pub fn convert(data: Vec<u8>) -> Result<Converted, Error> {
    let pdf = Pdf::new(data).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::PasswordRequired,
        LoadPdfError::Decryption(_) => Error::UnsupportedEncryption,
        LoadPdfError::Invalid => Error::InvalidPdf,
    })?;
    let mut fonts = text::Fonts::default();
    let mut assets = text::Assets::default();
    let mut pages = Vec::new();
    let mut report = Report::default();
    let mut work = text::MAX_WORK;
    for page in pdf.pages().iter() {
        let read = text::read(page, &mut fonts, &mut assets, &mut work);
        if work == 0 {
            return Err(Error::TooLarge);
        }
        report.pages += 1;
        report.unknown += read.unknown;
        report.turned += read.turned;
        if read.covered && read.glyphs.iter().all(|g| g.ch.is_whitespace()) {
            report.scanned += 1;
        }
        pages.push(read);
    }
    let styles: Vec<(bool, bool, bool)> = fonts
        .list
        .iter()
        .map(|f| (f.bold, f.italic, f.fixed))
        .collect();
    let flow = reflow::reflow(&pages, &styles, &mut work);
    drop(pages);
    if work == 0 {
        return Err(Error::TooLarge);
    }
    report.pictures = assets.images.left_out;
    let defaults = write::defaults(&flow.paragraphs());
    let mut package = write::Package::default();
    let (document, document_rels) = write::document(&flow, &fonts.list, &defaults, &mut package);
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    // The header and footer, default and first page, as present.
    let mut fixed = String::from(write::DOCUMENT_RELS);
    let mut margins = Vec::new();
    let variants = write::margin_parts(&flow.margins);
    let even = variants.iter().skip(2).step_by(3).any(Option::is_some);
    for (i, ((kind, _, id), variant)) in write::MARGIN_PARTS.iter().zip(variants).enumerate() {
        let Some((lines, width)) = variant else {
            continue;
        };
        let name = format!("{kind}{}.xml", i % 3 + 1);
        let tag = if *kind == "header" { "hdr" } else { "ftr" };
        let (xml, rels) = write::margin(tag, lines, width, &fonts.list, &defaults, &mut package);
        fixed.push_str(&format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{name}"/>"#
        ));
        if !rels.is_empty() {
            let rels = write::rels("", &rels, &package, &assets.images.list, &assets.links);
            parts.push((format!("word/_rels/{name}.rels"), rels.into_bytes()));
        }
        parts.push((format!("word/{name}"), xml.into_bytes()));
        margins.push(name);
    }
    let rels = write::rels(
        &fixed,
        &document_rels,
        &package,
        &assets.images.list,
        &assets.links,
    );
    let numbering = write::numbering(&flow.lists);
    let styles = write::styles(&fonts.list, &defaults);
    let mut out: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".into(),
            write::content_types(&margins).into_bytes(),
        ),
        (
            "_rels/.rels".into(),
            write::PACKAGE_RELS.as_bytes().to_vec(),
        ),
        ("word/document.xml".into(), document.into_bytes()),
        ("word/styles.xml".into(), styles.into_bytes()),
        ("word/numbering.xml".into(), numbering.into_bytes()),
        (
            "word/settings.xml".into(),
            write::settings(even).into_bytes(),
        ),
        ("word/_rels/document.xml.rels".into(), rels.into_bytes()),
    ];
    out.extend(parts);
    // Each picture written once, taken out of the document's pictures.
    for (slot, &image) in package.media.iter().enumerate() {
        if let Some(media) = assets.images.list.get_mut(image).and_then(Option::take) {
            let name = format!("word/media/image{}.{}", slot + 1, media.extension());
            out.push((name, media.data));
        }
    }
    Ok(Converted { parts: out, report })
}

#[cfg(test)]
mod tests;
