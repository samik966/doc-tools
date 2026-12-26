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
            Self::InvalidPdf => "This file isn't a valid PDF or is too damaged to read. If it opens elsewhere, save a new copy from there and try again.",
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
    /// Pages that are a picture without text: scans, kept as pictures.
    pub scanned: usize,
    /// Characters whose font doesn't say what they are.
    pub unknown: usize,
    /// Characters not upright on the page, left out.
    pub turned: usize,
    /// Pictures drawn turned or skewed, left out.
    pub skewed: usize,
    /// Pictures in a form Word can't show or this reader doesn't read, left out.
    pub unreadable: usize,
    /// Pictures left out once the memory for one conversion's pictures, or
    /// for decoding them, was spent.
    pub over_budget: usize,
}

/// A Word document's parts: each name in the package and its contents.
pub struct Converted {
    pub parts: Vec<(String, Vec<u8>)>,
    pub report: Report,
}

/// Whether the PDF `data` opens for conversion: a quick check when a file
/// is picked, with the errors [`convert`] would give for a damaged or
/// protected file.
pub fn check(data: Vec<u8>) -> Result<(), Error> {
    open(data).map(drop)
}

fn open(data: Vec<u8>) -> Result<Pdf, Error> {
    Pdf::new(data).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::PasswordRequired,
        LoadPdfError::Decryption(_) => Error::UnsupportedEncryption,
        LoadPdfError::Invalid => Error::InvalidPdf,
    })
}

/// A conversion under way: the PDF read and its content rebuilt, its
/// `word/document.xml` written a piece at a time ([`Conversion::document`]),
/// then its other parts ([`Conversion::parts`]). The document's XML, which
/// is hundreds of megabytes for thousands of pages, is then never held whole.
pub struct Conversion {
    flow: reflow::Flow,
    fonts: Vec<font::Font>,
    /// Each picture read, by its index in the document's pictures.
    images: Vec<Option<image::Media>>,
    links: Vec<String>,
    document: write::Document,
    report: Report,
}

impl Conversion {
    /// What the conversion couldn't carry over.
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// The next piece of `word/document.xml`, of about `size` bytes or more;
    /// empty once it is written whole.
    pub fn document(&mut self, size: usize) -> Vec<u8> {
        self.document
            .next(&self.flow, &self.fonts, size)
            .into_bytes()
    }

    /// The package's other parts: each name and its contents. Call once the
    /// document is written whole; the rest of it is written first otherwise.
    pub fn parts(mut self) -> Vec<(String, Vec<u8>)> {
        while !self.document.done() {
            self.document.next(&self.flow, &self.fonts, usize::MAX);
        }
        write::package(
            &self.flow,
            &self.fonts,
            &mut self.images,
            &self.links,
            self.document,
        )
    }
}

/// Read the PDF `data` and rebuild its content, for writing as a Word
/// document.
pub fn start(data: Vec<u8>) -> Result<Conversion, Error> {
    let pdf = open(data)?;
    let mut fonts = text::Fonts::default();
    let mut assets = text::Assets::default();
    let mut pages = Vec::new();
    let mut report = Report::default();
    let mut work = text::MAX_WORK;
    for page in pdf.pages().iter() {
        let mut read = text::read(page, &mut fonts, &mut assets, &mut work);
        read.shrink();
        if work == 0 {
            return Err(Error::TooLarge);
        }
        report.pages += 1;
        report.unknown += read.unknown;
        report.turned += read.turned;
        report.skewed += read.skewed;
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
    let flow = reflow::reflow(&pages, &styles, &mut work, &mut |i| assets.images.read(i));
    drop(pages);
    if work == 0 {
        return Err(Error::TooLarge);
    }
    report.unreadable += assets.images.left_out;
    report.over_budget += assets.images.over_budget;
    let document = write::Document::new(&flow);
    Ok(Conversion {
        flow,
        fonts: fonts.list,
        images: assets.images.list,
        links: assets.links,
        document,
        report,
    })
}

/// Convert the PDF `data` to the parts of a Word document, all at once.
pub fn convert(data: Vec<u8>) -> Result<Converted, Error> {
    let mut conversion = start(data)?;
    let report = conversion.report.clone();
    let document = std::iter::from_fn(|| {
        let piece = conversion.document(1 << 20);
        (!piece.is_empty()).then_some(piece)
    })
    .flatten()
    .collect();
    let mut parts = conversion.parts();
    // After the package's own parts, as Word writes it.
    let at = parts.len().min(2);
    parts.insert(at, ("word/document.xml".into(), document));
    Ok(Converted { parts, report })
}

#[cfg(test)]
mod tests;
