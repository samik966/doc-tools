//! WebAssembly surface of the shape engine. Argument and error conversion
//! only: the logic lives in `text-shape`.
//!
//! Error contract (parsed by `EngineError.from` in `web/src/platform/errors.ts`): the JS `Error`
//! message is `"<code>: <message>"`.

use text_shape::Error;
use wasm_bindgen::prelude::*;

fn to_js(error: Error) -> JsError {
    JsError::new(&match error {
        Error::MissingGlyph(c) => format!(
            "unsupported_text: The text has a character the bundled fonts can't show ({c})."
        ),
        Error::BadFont => {
            "bad_request: Something went wrong. Reload the page and try again.".into()
        }
    })
}

/// The bundled font files (`web/src/platform/fonts/<name>.woff`, and the
/// CJK slices) for shaping `text`, in the order `shape` takes them.
#[wasm_bindgen]
pub fn fonts_for(text: &str, bold: bool) -> Vec<String> {
    pdf_font::scripts::fonts_for(text, bold)
}

/// Shaped lines, in the format of `pdf_font::lines`, and the indices (in
/// the fonts given) of the fonts their glyphs come from, which their font
/// numbers index.
#[wasm_bindgen(getter_with_clone)]
pub struct Shaped {
    pub lines: Vec<u8>,
    pub fonts: Vec<u32>,
}

/// Shape each line of `text` (split at `\n`) with the fonts, given as one
/// concatenated buffer plus each file's byte length. `language`, a BCP 47
/// tag, picks the regional forms of Chinese characters.
#[wasm_bindgen]
pub fn shape(
    fonts: Vec<u8>,
    lengths: Vec<u32>,
    text: &str,
    language: Option<String>,
) -> Result<Shaped, JsError> {
    let mut files = Vec::with_capacity(lengths.len());
    let mut rest = fonts.as_slice();
    for &len in &lengths {
        let (file, tail) = rest
            .split_at_checked(len as usize) // usize is 32 bits on wasm32
            .ok_or_else(|| to_js(Error::BadFont))?;
        files.push(file);
        rest = tail;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let (lines, used) = text_shape::shape(&files, &lines, language.as_deref()).map_err(to_js)?;
    Ok(Shaped {
        lines: lines.encode(),
        fonts: used.iter().map(|&i| i as u32).collect(), // usize is 32 bits on wasm32
    })
}
