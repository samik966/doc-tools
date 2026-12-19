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
    // usize is 32 bits on wasm32.
    pdf_ops::page_count(&single(data))
        .map(|n| n as u32)
        .map_err(to_js)
}

/// Split one file into several. `pages` holds every group's 0-based page
/// indices back to back; `group_lengths` says how many belong to each group.
///
/// Returns the PDFs back to back behind a header of little-endian `u32`s: the
/// number of files, then each file's byte length. Read by `unpack` in
/// `web/src/engines/pdf/packed.ts`.
#[wasm_bindgen]
pub fn split(data: Vec<u8>, pages: Vec<u32>, group_lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
    let groups = pdf_ops::groups_from_flat(&pages, &group_lengths).map_err(to_js)?;
    let files = pdf_ops::split(&single(data), &groups).map_err(to_js)?;

    let body: usize = files.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(4 * (files.len() + 1) + body);
    for n in std::iter::once(files.len()).chain(files.iter().map(Vec::len)) {
        out.extend_from_slice(&(n as u32).to_le_bytes()); // usize is 32 bits on wasm32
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
    let len = data.len() as u32; // usize is 32 bits on wasm32
    Files::from_concatenated(data, &[len])
}

/// Whether an image can be embedded without decoding. The first 256 KB of
/// the file is enough.
#[wasm_bindgen]
pub fn can_embed_image(head: Vec<u8>) -> bool {
    pdf_ops::can_embed(&head)
}

/// One page per image. The images arrive as in `pdf_ops::images_from_flat`;
/// `layout` is `[paper width, paper height, margin]` in points, with a zero
/// paper size meaning "fit each image".
#[wasm_bindgen]
pub fn images_to_pdf(
    data: Vec<u8>,
    lengths: Vec<u32>,
    kinds: Vec<u8>,
    sizes: Vec<u32>,
    layout: Vec<f32>,
) -> Result<Vec<u8>, JsError> {
    let images = pdf_ops::images_from_flat(&data, &lengths, &kinds, &sizes).map_err(to_js)?;
    let (width, height, margin) = match layout.as_slice() {
        [w, h, m] => (*w, *h, *m),
        _ => return Err(to_js(pdf_ops::Error::BadRequest)),
    };
    let paper = (width > 0.0 && height > 0.0).then_some((width, height));
    pdf_ops::images_to_pdf(&images, pdf_ops::Layout { paper, margin }).map_err(to_js)
}
