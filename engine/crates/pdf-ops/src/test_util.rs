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

/// Three pages with bookmarks and a form:
/// - Bookmarks "One" (page 1), "Two" (page 2, by a named go-to action) with
///   "Two.One" below it (page 3, named), and "Web" (a web link).
/// - Fields "name" (one widget, page 1) and "choice" (a radio group with a
///   widget on pages 2 and 3). Page 1 also links to the name "two".
pub fn navigable() -> Vec<u8> {
    build(&[
        "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R /Names << /Dests 11 0 R >> /AcroForm << /Fields [12 0 R 13 0 R] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 16 0 R >> >> /NeedAppearances true >> >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 200 200] >>",
        "<< /Type /Page /Parent 2 0 R /Annots [12 0 R 17 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /Annots [14 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /Annots [15 0 R] >>",
        "<< /Type /Outlines /First 7 0 R /Last 10 0 R /Count 4 >>",
        "<< /Title (One) /Parent 6 0 R /Next 8 0 R /Dest [3 0 R /Fit] >>",
        "<< /Title (Two) /Parent 6 0 R /Prev 7 0 R /Next 10 0 R /First 9 0 R /Last 9 0 R /Count 1 /A << /S /GoTo /D (two) >> >>",
        "<< /Title (Two.One) /Parent 8 0 R /Dest (three) >>",
        "<< /Title (Web) /Parent 6 0 R /Prev 8 0 R /A << /S /URI /URI (https://example.com/) >> >>",
        "<< /Names [(three) [5 0 R /Fit] (two) << /D [4 0 R /XYZ 0 200 0] >>] >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [10 10 100 30] /P 3 0 R >>",
        "<< /FT /Btn /Ff 49152 /T (choice) /Kids [14 0 R 15 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /Parent 13 0 R /Rect [10 10 30 30] /P 4 0 R /AS /Off >>",
        "<< /Type /Annot /Subtype /Widget /Parent 13 0 R /Rect [10 10 30 30] /P 5 0 R /AS /Off >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest (two) >>",
    ])
}

/// The page a destination array leads to, as an output page index.
fn dest_page(pdf: &hayro_syntax::Pdf, dest: &hayro_syntax::object::Array<'_>) -> Option<usize> {
    use hayro_syntax::object::{MaybeRef, ObjectIdentifier};
    let MaybeRef::Ref(r) = dest.raw_iter().next()? else {
        return None;
    };
    let id = ObjectIdentifier::from(r);
    pdf.pages()
        .iter()
        .position(|p| p.raw().obj_id() == Some(id))
}

/// Bookmarks as (depth, title, page index), in order.
pub fn outline(bytes: &[u8]) -> Vec<(usize, String, Option<usize>)> {
    use hayro_syntax::object::{Array, Dict, String as SrcString};
    fn items(
        pdf: &hayro_syntax::Pdf,
        item: Option<Dict<'_>>,
        depth: usize,
        out: &mut Vec<(usize, String, Option<usize>)>,
    ) {
        let mut item = item;
        while let Some(dict) = item {
            let title = dict.get::<SrcString<'_>>(b"Title").unwrap();
            let page = dict
                .get::<Array<'_>>(b"Dest")
                .and_then(|d| dest_page(pdf, &d));
            out.push((
                depth,
                String::from_utf8_lossy(title.as_bytes()).into_owned(),
                page,
            ));
            items(pdf, dict.get::<Dict<'_>>(b"First"), depth + 1, out);
            item = dict.get::<Dict<'_>>(b"Next");
        }
    }
    let pdf = hayro_syntax::Pdf::new(bytes.to_vec()).unwrap();
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).unwrap();
    let mut out = Vec::new();
    if let Some(outlines) = catalog.get::<Dict<'_>>(b"Outlines") {
        items(&pdf, outlines.get::<Dict<'_>>(b"First"), 0, &mut out);
    }
    out
}

/// Top-level form fields as (name, number of kids).
pub fn fields(bytes: &[u8]) -> Vec<(String, usize)> {
    use hayro_syntax::object::{Array, Dict, String as SrcString};
    let pdf = hayro_syntax::Pdf::new(bytes.to_vec()).unwrap();
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).unwrap();
    let Some(form) = catalog.get::<Dict<'_>>(b"AcroForm") else {
        return Vec::new();
    };
    form.get::<Array<'_>>(b"Fields")
        .unwrap()
        .iter::<Dict<'_>>()
        .map(|field| {
            let name = field.get::<SrcString<'_>>(b"T").unwrap();
            let kids = field
                .get::<Array<'_>>(b"Kids")
                .map_or(0, |k| k.iter::<Dict<'_>>().count());
            (String::from_utf8_lossy(name.as_bytes()).into_owned(), kids)
        })
        .collect()
}

/// The page each link on page `index` leads to.
pub fn link_targets(bytes: &[u8], index: usize) -> Vec<Option<usize>> {
    use hayro_syntax::object::{Array, Dict, Name};
    let pdf = hayro_syntax::Pdf::new(bytes.to_vec()).unwrap();
    let page = pdf.pages().get(index).unwrap();
    let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else {
        return Vec::new();
    };
    annots
        .iter::<Dict<'_>>()
        .filter(|a| a.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Link"))
        .map(|a| {
            a.get::<Array<'_>>(b"Dest")
                .and_then(|d| dest_page(&pdf, &d))
        })
        .collect()
}

/// A zlib stream holding `data` in one stored (uncompressed) deflate block.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap();
    let mut out = vec![0x78, 0x01, 0x01];
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(data);
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// The words `pdftotext -bbox` reads on page `page` (1-based), each with
/// its left and top in points. `None` locally when poppler is missing;
/// fails in CI.
pub fn words(pdf: &[u8], page: usize) -> Option<Vec<(String, f32, f32)>> {
    Some(
        word_boxes(pdf, page)?
            .into_iter()
            .map(|(text, [x0, y0, ..])| (text, x0, y0))
            .collect(),
    )
}

/// As [`words`], each with its box: left, top, right and bottom.
pub fn word_boxes(pdf: &[u8], page: usize) -> Option<Vec<(String, [f32; 4])>> {
    let dir = std::env::temp_dir().join(format!("pdf-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{}.pdf", COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&file, pdf).unwrap();
    let page = page.to_string();
    let out = match Command::new("pdftotext")
        .args(["-bbox", "-f", &page, "-l", &page])
        .arg(&file)
        .arg("-")
        .output()
    {
        Ok(out) => out,
        Err(_) if std::env::var_os("CI").is_none() => return None,
        Err(e) => panic!("pdftotext is required in CI: {e}"),
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let html = String::from_utf8_lossy(&out.stdout).into_owned();
    let attr = |tag: &str, name: &str| -> f32 {
        let start = tag.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        let end = start + tag[start..].find('"').unwrap();
        tag[start..end].parse().unwrap()
    };
    Some(
        html.split("<word ")
            .skip(1)
            .map(|rest| {
                let (tag, rest) = rest.split_once('>').unwrap();
                let (text, _) = rest.split_once("</word>").unwrap();
                let text = text
                    .replace("&amp;", "&")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">");
                let side = |name| attr(tag, name);
                (
                    text,
                    [side("xMin"), side("yMin"), side("xMax"), side("yMax")],
                )
            })
            .collect(),
    )
}
