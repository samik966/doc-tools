//! WebAssembly surface of the Word engine. Argument and error conversion
//! only: all logic lives in `docx` and `typeset`.
//!
//! Error contract (parsed by `web/src/engines/docx/client.ts`): the JS
//! `Error` message is `"<code>: <message>"`, where `<code>` is `docx::Error::code()`.

use docx::Error;
use std::fmt::Write;
use typeset::model::ImageData;
use wasm_bindgen::prelude::*;

fn to_js(error: Error) -> JsError {
    JsError::new(&format!("{}: {error}", error.code()))
}

/// A Word document, read once: list its fonts, then render it with them.
/// Free it with `free()` when done.
#[wasm_bindgen]
pub struct Conversion {
    document: typeset::model::Document,
    report: docx::Report,
    pages: usize,
    missing: usize,
    missing_images: usize,
}

#[wasm_bindgen]
impl Conversion {
    #[wasm_bindgen(constructor)]
    pub fn new(data: &[u8]) -> Result<Conversion, JsError> {
        let (document, report) = docx::read(data).map_err(to_js)?;
        Ok(Conversion {
            document,
            report,
            pages: 0,
            missing: 0,
            missing_images: 0,
        })
    }

    /// Indexes of the images PDF can't hold as they are (GIF, BMP, PNG
    /// with transparency, …): decode each one's `image` and pass the result
    /// to `decoded`. Those left as they are aren't drawn.
    pub fn undecoded(&self) -> Vec<u32> {
        self.document
            .images
            .iter()
            .enumerate()
            .filter(|(_, image)| {
                matches!(image, ImageData::Encoded(data) if !pdf_image::can_embed(data))
            })
            .filter_map(|(i, _)| u32::try_from(i).ok())
            .collect()
    }

    /// The file of image `index`, as stored in the document.
    pub fn image(&self, index: u32) -> Vec<u8> {
        match self.document.images.get(index as usize) {
            Some(ImageData::Encoded(data)) => data.clone(),
            _ => Vec::new(),
        }
    }

    /// Replace image `index` with decoded 8-bit RGB and optional alpha,
    /// each zlib-compressed.
    pub fn decoded(
        &mut self,
        index: u32,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
        alpha: Option<Vec<u8>>,
    ) {
        if let Some(image) = self.document.images.get_mut(index as usize) {
            *image = ImageData::Samples {
                width,
                height,
                rgb,
                alpha,
            };
        }
    }

    /// Names of the font files the document needs, one per line, e.g.
    /// `carlito-regular` or `carlito-bold-ext`. Pass them to `render` in this order.
    pub fn fonts(&self) -> String {
        typeset::fonts_needed(&self.document)
            .iter()
            .map(|(face, extended)| face.file_name(*extended))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The PDF, with streams uncompressed. `fonts` holds the files named by
    /// `fonts`, back to back, with each one's length in `lengths`.
    pub fn render(&mut self, fonts: &[u8], lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
        let mut files = Vec::with_capacity(lengths.len());
        let mut offset = 0usize;
        for length in lengths {
            let end = offset + length as usize; // usize is 32 bits on wasm32
            files.push(
                fonts.get(offset..end).ok_or_else(|| {
                    JsError::new("bad_request: Font lengths don't match the data.")
                })?,
            );
            offset = end;
        }
        let rendered =
            typeset::render(&self.document, &files).map_err(|e| to_js(Error::Typeset(e)))?;
        (self.pages, self.missing, self.missing_images) = (
            rendered.pages,
            rendered.missing_glyphs,
            rendered.missing_images,
        );
        Ok(rendered.pdf)
    }

    /// What the conversion changed or left out, after `render`, as
    /// tab-separated lines (read by `web/src/engines/docx/worker.ts`): `pages`,
    /// `missing`, `pictures`, `equations`, `footnotes`, `numberFormats`
    /// (list labels written as decimal) with a count, and `font` with the
    /// original name and its replacement.
    pub fn report(&self) -> String {
        let report = &self.report;
        let mut text = String::new();
        for (key, count) in [
            ("pages", self.pages),
            ("missing", self.missing),
            ("pictures", report.pictures + self.missing_images),
            ("equations", report.equations),
            ("footnotes", report.footnotes),
            ("numberFormats", report.number_formats),
        ] {
            let _ = writeln!(text, "{key}\t{count}");
        }
        for (name, family) in &report.substitutions {
            let _ = writeln!(
                text,
                "font\t{}\t{}",
                name.replace(['\t', '\n'], " "),
                family.display_name()
            );
        }
        text
    }
}
