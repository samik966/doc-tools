//! WebAssembly surface of the Word engine. Argument and error conversion
//! only: all logic lives in `docx` and `typeset`.
//!
//! Error contract (parsed by `web/src/engines/docx/client.ts`): the JS
//! `Error` message is `"<code>: <message>"`, where `<code>` is `docx::Error::code()`.

use docx::Error;
use std::fmt::Write;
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
        })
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
        (self.pages, self.missing) = (rendered.pages, rendered.missing_glyphs);
        Ok(rendered.pdf)
    }

    /// What the conversion changed or left out, after `render`, as
    /// tab-separated lines (read by `web/src/engines/docx/worker.ts`): `pages`,
    /// `missing`, `pictures`, `tables`, `equations`, `footnotes`, `numberFormats`
    /// (list labels written as decimal) and `headers` with a count, and `font` with the original name and its replacement.
    pub fn report(&self) -> String {
        let report = &self.report;
        let mut text = String::new();
        for (key, count) in [
            ("pages", self.pages),
            ("missing", self.missing),
            ("pictures", report.pictures),
            ("tables", report.tables),
            ("equations", report.equations),
            ("footnotes", report.footnotes),
            ("numberFormats", report.number_formats),
            ("headers", report.headers_footers),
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
