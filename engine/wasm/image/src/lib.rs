//! WebAssembly surface of the image engine's PNG colour reduction (ADR
//! 0018). Argument and error conversion only: all logic lives in
//! `png-reduce`.
//!
//! Error contract, as for the other engines: the JS `Error` message is
//! `"<code>: <message>"`, where `<code>` is `png_reduce::Error::code()`.

use png_reduce::{Error, Outcome};
use wasm_bindgen::prelude::*;

fn to_js(error: Error) -> JsError {
    JsError::new(&format!("{}: {error}", error.code()))
}

/// What reduction gave: a palette PNG, or why there is none.
#[wasm_bindgen]
pub struct Reduced {
    png: Vec<u8>,
    /// Palette entries used; 0 without a PNG.
    #[wasm_bindgen(readonly)]
    pub colours: u32,
    /// Every pixel kept.
    #[wasm_bindgen(readonly)]
    pub exact: bool,
    status: &'static str,
}

#[wasm_bindgen]
impl Reduced {
    /// `palette`, `not_lossless` (only an exact palette was allowed, and the
    /// image has more than 256 colours or 16-bit samples) or `too_detailed`
    /// (256 colours would visibly change it).
    pub fn status(&self) -> String {
        self.status.to_owned()
    }

    /// The PNG, moved out (empty without a palette).
    pub fn take_png(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.png)
    }
}

impl From<Outcome> for Reduced {
    fn from(outcome: Outcome) -> Self {
        let none = |status| Reduced {
            png: Vec::new(),
            colours: 0,
            exact: false,
            status,
        };
        match outcome {
            Outcome::Palette {
                png,
                colours,
                exact,
            } => Reduced {
                png,
                colours: colours as u32,
                exact,
                status: "palette",
            },
            Outcome::NotLossless => none("not_lossless"),
            Outcome::TooDetailed => none("too_detailed"),
        }
    }
}

/// Reduce a PNG file. Without `quality` (0–1) only an exact palette is made.
#[wasm_bindgen]
pub fn reduce_png(data: &[u8], quality: Option<f32>, max_pixels: f64) -> Result<Reduced, JsError> {
    png_reduce::reduce_png(data, quality, max_pixels as u64)
        .map(Reduced::from)
        .map_err(to_js)
}

/// Reduce straight RGBA pixels, as read from a canvas, with the body of an
/// iCCP chunk for their colours when they aren't sRGB.
#[wasm_bindgen]
pub fn reduce_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    quality: Option<f32>,
    iccp: Option<Vec<u8>>,
) -> Result<Reduced, JsError> {
    png_reduce::reduce_rgba(rgba, width, height, quality, iccp.as_deref())
        .map(Reduced::from)
        .map_err(to_js)
}
