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

/// Names of the font files the document needs, one per line, e.g.
/// `carlito-regular` or `carlito-bold-ext`. Pass them to `convert` in this order.
#[wasm_bindgen]
pub fn fonts_needed(data: &[u8]) -> Result<String, JsError> {
    let faces = docx::fonts_needed(data).map_err(to_js)?;
    Ok(faces
        .iter()
        .map(|(face, extended)| face.file_name(*extended))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Convert to PDF. `fonts` holds the files named by `fonts_needed`, back to
/// back, with each one's length in `lengths`.
///
/// Returns a little-endian `u32` length, the PDF, then the report as
/// tab-separated lines (read by `web/src/engines/docx/worker.ts`):
/// `pages`, `missing`, `pictures`, `tables`, `equations` and `footnotes`
/// with a count, and `font` with the original name and its replacement.
#[wasm_bindgen]
pub fn convert(data: &[u8], fonts: &[u8], lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
    let mut files = Vec::with_capacity(lengths.len());
    let mut offset = 0usize;
    for length in lengths {
        let end = offset + length as usize; // usize is 32 bits on wasm32
        files.push(
            fonts
                .get(offset..end)
                .ok_or_else(|| JsError::new("bad_request: Font lengths don't match the data."))?,
        );
        offset = end;
    }
    let (rendered, report) = docx::convert(data, &files).map_err(to_js)?;
    let mut text = String::new();
    for (key, count) in [
        ("pages", rendered.pages),
        ("missing", rendered.missing_glyphs),
        ("pictures", report.pictures),
        ("tables", report.tables),
        ("equations", report.equations),
        ("footnotes", report.footnotes),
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
    let mut out = Vec::with_capacity(4 + rendered.pdf.len() + text.len());
    out.extend_from_slice(&(rendered.pdf.len() as u32).to_le_bytes());
    out.extend_from_slice(&rendered.pdf);
    out.extend_from_slice(text.as_bytes());
    Ok(out)
}
