//! WebAssembly surface of the render engine. Argument and error conversion
//! only: all logic lives in `pdf-render`.
//!
//! Error contract, as for the PDF engine: the JS `Error` message is
//! `"<code>: <message>"`, where `<code>` is `pdf_render::Error::code()`.

use pdf_render::Error;
use wasm_bindgen::prelude::*;

fn to_js(error: Error) -> JsError {
    JsError::new(&format!("{}: {error}", error.code()))
}

/// An open PDF. Free it with `free()` when done.
#[wasm_bindgen]
pub struct Document(pdf_render::Document);

#[wasm_bindgen]
impl Document {
    #[wasm_bindgen(constructor)]
    pub fn new(data: Vec<u8>) -> Result<Document, JsError> {
        pdf_render::Document::open(data).map(Self).map_err(to_js)
    }

    /// Number of pages. usize is 32 bits on wasm32.
    pub fn page_count(&self) -> u32 {
        self.0.page_count() as u32
    }

    /// Displayed width and height of every page in points, back to back.
    pub fn page_sizes(&self) -> Vec<f32> {
        (0..self.0.page_count())
            .filter_map(|i| self.0.page_size(i))
            .flat_map(|(w, h)| [w, h])
            .collect()
    }

    /// Render page `index` at `scale` pixels per point.
    pub fn render(&self, index: u32, scale: f32) -> Result<Bitmap, JsError> {
        let b = self.0.render(index as usize, scale).map_err(to_js)?;
        Ok(Bitmap {
            width: b.width,
            height: b.height,
            rgba: b.rgba,
        })
    }
}

/// Opaque RGBA pixels, row by row.
#[wasm_bindgen]
pub struct Bitmap {
    #[wasm_bindgen(readonly)]
    pub width: u32,
    #[wasm_bindgen(readonly)]
    pub height: u32,
    rgba: Vec<u8>,
}

#[wasm_bindgen]
impl Bitmap {
    /// The pixels, moved out: a second call returns nothing.
    pub fn take_rgba(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.rgba)
    }
}
