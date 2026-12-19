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
