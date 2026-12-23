//! Organize: a new page order, with pages left out and turned as chosen.

use crate::{Error, Files, Output, PageSpec};

/// Build a PDF from `pages`, in that order: each is a 0-based source index
/// and extra clockwise quarter turns. Pages not listed are left out.
///
/// Bookmarks, forms, tags, layers and other document-level entries are kept:
/// they follow their pages, and links to pages left out become null. Page
/// labels are kept only when every page stays in its order.
///
/// Errors: [`Error::NoInput`] without a file, the file's open error,
/// [`Error::NoPages`] for no pages, [`Error::PageOutOfRange`] for an index
/// past the last page, and [`Error::BadRequest`] for a page listed twice
/// (its annotations can belong to one page only).
pub fn organize(file: &Files, pages: &[(usize, u8)]) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    if pages.is_empty() {
        return Err(Error::NoPages);
    }
    if let Some(&(page, _)) = pages.iter().find(|(p, _)| *p >= count) {
        return Err(Error::PageOutOfRange { page, count });
    }
    let mut seen = std::collections::HashSet::new();
    if !pages.iter().all(|&(p, _)| seen.insert(p)) {
        return Err(Error::BadRequest);
    }
    let specs: Vec<PageSpec> = pages
        .iter()
        .map(|&(index, turns)| PageSpec {
            turns,
            ..PageSpec::from(index)
        })
        .collect();
    // The kept pages' share of the file.
    let share = file.size(0) / src.pages().len().max(1) * specs.len();
    let mut out = Output::with_capacity(crate::import::room_for(share));
    let mut importer = out.importer(&src);
    importer.catalog();
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, qpdf_check};
    use hayro_syntax::Pdf;

    fn file(name: &str) -> Files {
        Files::from_vecs(vec![fixture(name)])
    }

    /// Each output page's rotation.
    fn rotations(pdf: &[u8]) -> Vec<i32> {
        let doc = Pdf::new(pdf.to_vec()).unwrap();
        doc.pages()
            .iter()
            .map(|p| p.raw().get::<i32>(b"Rotate").unwrap_or(0))
            .collect()
    }

    /// Whether the catalog kept the fixture's `/Lang`, a document-level entry.
    fn kept_catalog(pdf: &[u8]) -> bool {
        let doc = Pdf::new(pdf.to_vec()).unwrap();
        let root = doc
            .xref()
            .get::<hayro_syntax::object::Dict<'_>>(doc.xref().root_id())
            .unwrap();
        root.contains_key(b"Lang")
    }

    #[test]
    fn reorders_drops_and_turns_pages() {
        // The fixture's pages inherit /Rotate 90.
        let pdf = organize(&file("inherited-3p.pdf"), &[(2, 1), (0, 0)]).unwrap();
        qpdf_check(&pdf);
        assert_eq!(rotations(&pdf), [180, 90]);
    }

    #[test]
    fn keeps_document_entries_in_any_order() {
        let f = file("text-2p.pdf");
        assert!(kept_catalog(&organize(&f, &[(0, 1), (1, 0)]).unwrap()));
        assert!(kept_catalog(&organize(&f, &[(1, 0), (0, 0)]).unwrap()));
        assert!(kept_catalog(&organize(&f, &[(1, 0)]).unwrap()));
    }

    #[test]
    fn rejects_bad_requests() {
        let f = file("text-2p.pdf");
        assert!(matches!(organize(&f, &[]), Err(Error::NoPages)));
        assert!(matches!(
            organize(&f, &[(0, 0), (0, 1)]),
            Err(Error::BadRequest)
        ));
        assert!(matches!(
            organize(&f, &[(2, 0)]),
            Err(Error::PageOutOfRange { page: 2, count: 2 })
        ));
        assert!(matches!(
            organize(&Files::from_vecs(vec![]), &[(0, 0)]),
            Err(Error::NoInput)
        ));
    }
}
