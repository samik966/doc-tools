//! WebAssembly surface of the PDF engine. Argument and error conversion only:
//! all logic lives in `pdf-ops`.
//!
//! Error contract (parsed by `web/src/engines/pdf/client.ts`): the JS `Error`
//! message is `"<code>: <message>"`, where `<code>` is `pdf_ops::Error::code()`.

use pdf_ops::{Error, Files};
use wasm_bindgen::prelude::*;

fn to_js(error: Error) -> JsError {
    JsError::new(&format!("{}: {error}", error.code()))
}

/// Merge files given as one concatenated buffer plus each file's byte length.
#[wasm_bindgen]
pub fn merge(data: Vec<u8>, lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
    pdf_ops::merge(&Files::from_concatenated(data, &lengths)).map_err(to_js)
}

/// Number of pages in one file.
#[wasm_bindgen]
pub fn page_count(data: Vec<u8>) -> Result<u32, JsError> {
    let count = pdf_ops::page_count(&single(data)).map_err(to_js)?;
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

/// Split one file into several. `pages` holds every group's 0-based page
/// indices back to back; `group_lengths` says how many belong to each group.
///
/// Returns the PDFs back to back behind a header of little-endian `u32`s: the
/// number of files, then each file's byte length.
#[wasm_bindgen]
pub fn split(data: Vec<u8>, pages: Vec<u32>, group_lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
    let mut rest = pages.as_slice();
    let mut groups = Vec::with_capacity(group_lengths.len());
    for &len in &group_lengths {
        let (group, tail) = rest.split_at(rest.len().min(len as usize));
        groups.push(group.iter().map(|&p| p as usize).collect());
        rest = tail;
    }
    let files = pdf_ops::split(&single(data), &groups).map_err(to_js)?;

    let body: usize = files.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(4 * (files.len() + 1) + body);
    let header = std::iter::once(files.len()).chain(files.iter().map(Vec::len));
    for n in header {
        out.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
    }
    for file in &files {
        out.extend_from_slice(file);
    }
    Ok(out)
}

/// Turn page `i` clockwise by `turns[i]` quarter turns.
#[wasm_bindgen]
pub fn rotate(data: Vec<u8>, turns: Vec<u8>) -> Result<Vec<u8>, JsError> {
    pdf_ops::rotate(&single(data), &turns).map_err(to_js)
}

/// One file, without copying its bytes.
fn single(data: Vec<u8>) -> Files {
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    Files::from_concatenated(data, &[len])
}
