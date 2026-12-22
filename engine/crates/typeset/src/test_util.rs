//! Shared helpers for tests: the bundled fonts.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::font::{FaceId, Font};
use std::path::PathBuf;

/// Raw bytes of a bundled font file, from `web/src/engines/docx/fonts`.
pub fn font_bytes(face: FaceId, extended: bool) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../web/src/engines/docx/fonts")
        .join(format!("{}.woff", face.file_name(extended)));
    std::fs::read(&path).unwrap_or_else(|e| panic!("font {}: {e}", path.display()))
}

/// A bundled font, parsed.
pub fn font(face: FaceId, extended: bool) -> Font {
    Font::parse(&font_bytes(face, extended)).expect("bundled font parses")
}

/// Run `tool` with `args` on `pdf` written to a temporary file; returns its
/// standard output. `None` locally when the tool is missing; fails in CI.
pub fn run_on_pdf(tool: &str, args: &[&str], pdf: &[u8]) -> Option<String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("typeset-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{}.pdf", COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&file, pdf).unwrap();
    match std::process::Command::new(tool)
        .args(args)
        .arg(&file)
        .args(if tool == "pdftotext" {
            &["-"][..]
        } else {
            &[][..]
        })
        .output()
    {
        Ok(out) => {
            assert!(
                out.status.success(),
                "{tool} {args:?} failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        Err(_) if std::env::var_os("CI").is_none() => None,
        Err(e) => panic!("{tool} is required in CI: {e}"),
    }
}

use crate::font::Family;
use crate::model::{
    Baseline, Block, Document, Inline, PageSetup, Paragraph, ParagraphStyle, RunStyle, Section,
};

/// Carlito Regular, 11 pt, black: Word's default body text.
pub fn body() -> RunStyle {
    RunStyle {
        face: FaceId {
            family: Family::Carlito,
            bold: false,
            italic: false,
        },
        size: 11.0,
        color: [0, 0, 0],
        underline: false,
        strike: false,
        baseline: Baseline::Normal,
        background: None,
        char_spacing: 0.0,
        link: None,
    }
}

/// A paragraph of one run of body text.
pub fn paragraph(text: &str, style: ParagraphStyle) -> Paragraph {
    Paragraph {
        style,
        inlines: vec![Inline::Text(text.into(), body())],
        mark: body(),
        outline: None,
        anchors: Vec::new(),
    }
}

/// One Letter-size section with these paragraphs.
pub fn document(paragraphs: Vec<Paragraph>) -> Document {
    Document {
        sections: vec![Section::new(
            PageSetup::default(),
            paragraphs.into_iter().map(Block::Paragraph).collect(),
        )],
        title: None,
        links: Vec::new(),
        images: Vec::new(),
        footnotes: Vec::new(),
        endnotes: Vec::new(),
    }
}

/// The fonts `document` needs, loaded from the bundled files.
pub fn fonts_for(document: &Document) -> Vec<Vec<u8>> {
    crate::fonts_needed(document)
        .into_iter()
        .map(|(face, ext)| font_bytes(face, ext))
        .collect()
}
