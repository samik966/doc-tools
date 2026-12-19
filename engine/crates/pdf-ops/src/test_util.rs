//! Shared helpers for tests: fixtures and output validation.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Read `tests/fixtures/<name>` from the repo root.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

/// Number of pages, as read back by the parser.
pub fn page_count(pdf: &[u8]) -> usize {
    hayro_syntax::Pdf::new(pdf.to_vec()).unwrap().pages().len()
}

/// Run qpdf with `args` on `pdf` and return its standard output; asserts
/// success. `None` locally when qpdf is missing; fails in CI.
pub fn qpdf(pdf: &[u8], args: &[&str]) -> Option<String> {
    let dir = std::env::temp_dir().join(format!("pdf-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{}.pdf", COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&file, pdf).unwrap();
    match Command::new("qpdf").args(args).arg(&file).output() {
        Ok(out) => {
            assert!(
                out.status.success(),
                "qpdf {args:?} failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        Err(_) if std::env::var_os("CI").is_none() => None,
        Err(e) => panic!("qpdf is required in CI: {e}"),
    }
}

/// Validate with `qpdf --check`. Skips locally when qpdf is missing; fails in CI.
pub fn qpdf_check(pdf: &[u8]) {
    let dir = std::env::temp_dir().join(format!("pdf-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Unique per call: parallel tests must never share a file.
    let file = dir.join(format!("{}.pdf", COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&file, pdf).unwrap();
    match Command::new("qpdf").arg("--check").arg(&file).output() {
        Ok(out) => assert!(
            out.status.success(),
            "qpdf --check failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(_) if std::env::var_os("CI").is_none() => {
            eprintln!("qpdf not installed: skipping validation (sudo apt-get install -y qpdf)");
        }
        Err(e) => panic!("qpdf is required in CI: {e}"),
    }
}

/// A PDF from object bodies; object `i + 1` is `objects[i]`, the first is the catalog.
pub fn build(objects: &[&str]) -> Vec<u8> {
    build_with_trailer(objects, "")
}

/// Like [`build`], with `extra` added to the trailer dictionary.
pub fn build_with_trailer(objects: &[&str], extra: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R {extra}>>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// A stream object body holding `data`.
pub fn stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}
