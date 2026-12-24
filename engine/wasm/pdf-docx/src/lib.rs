//! WebAssembly surface of the PDF to Word engine. Argument and error
//! conversion only: all logic lives in `pdf-docx`.
//!
//! Error contract (parsed by `EngineError.from` in `web/src/platform/errors.ts`): the JS
//! `Error` message is `"<code>: <message>"`, where `<code>` is `pdf_docx::Error::code()`.

use wasm_bindgen::prelude::*;

/// Whether the PDF opens for conversion; the errors of `Document::new`.
#[wasm_bindgen]
pub fn check(data: Vec<u8>) -> Result<(), JsError> {
    pdf_docx::check(data).map_err(|e| JsError::new(&format!("{}: {e}", e.code())))
}

/// A Word document's parts, taken out one at a time so that only one copy
/// of each crosses into JavaScript. Free it with `free()` when done.
#[wasm_bindgen]
pub struct Document {
    parts: Vec<(String, Vec<u8>)>,
    report: pdf_docx::Report,
}

#[wasm_bindgen]
impl Document {
    #[wasm_bindgen(constructor)]
    pub fn new(data: Vec<u8>) -> Result<Document, JsError> {
        let converted =
            pdf_docx::convert(data).map_err(|e| JsError::new(&format!("{}: {e}", e.code())))?;
        Ok(Document {
            parts: converted.parts,
            report: converted.report,
        })
    }

    /// The parts' names in the package, one per line.
    pub fn names(&self) -> String {
        self.parts
            .iter()
            .map(|p| p.0.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Part `index`'s contents, taken out.
    pub fn take(&mut self, index: u32) -> Vec<u8> {
        self.parts
            .get_mut(index as usize)
            .map(|p| std::mem::take(&mut p.1))
            .unwrap_or_default()
    }

    /// What the conversion couldn't carry over, as tab-separated lines
    /// (read by `web/src/engines/pdf-docx/worker.ts`): `pages`, `scanned`,
    /// `unknown`, `turned`, `skewed`, `unreadable` and `over_budget`, each with a count.
    pub fn report(&self) -> String {
        let r = &self.report;
        format!(
            "pages\t{}\nscanned\t{}\nunknown\t{}\nturned\t{}\nskewed\t{}\nunreadable\t{}\nover_budget\t{}\n",
            r.pages, r.scanned, r.unknown, r.turned, r.skewed, r.unreadable, r.over_budget
        )
    }
}
