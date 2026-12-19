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
