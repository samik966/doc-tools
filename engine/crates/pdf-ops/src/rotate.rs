//! Rotate: turn pages clockwise, keeping everything else about the document.

use crate::{Error, Files, Output, PageSpec};

/// Turn page `i` clockwise by `turns[i]` quarter turns, added to its current
/// rotation. Pages past the end of `turns` are left as they are. Bookmarks,
/// forms and other document-level entries are kept.
///
/// Errors: [`Error::NoInput`] without a file, the file's open error, and
/// [`Error::PageOutOfRange`] when `turns` is longer than the document.
pub fn rotate(file: &Files, turns: &[u8]) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    if turns.len() > count {
        return Err(Error::PageOutOfRange {
            page: turns.len() - 1,
            count,
        });
    }
    let specs: Vec<PageSpec> = (0..count)
        .map(|index| PageSpec {
            turns: turns.get(index).copied().unwrap_or(0),
            ..PageSpec::from(index)
        })
        .collect();
    let mut out = Output::new();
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

    fn rotations(pdf: &[u8]) -> Vec<i32> {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        doc.pages()
            .iter()
            .map(|p| p.raw().get::<i32>(b"Rotate").unwrap())
            .collect()
    }

    #[test]
    fn turns_selected_pages_and_keeps_the_rest() {
        let f = Files::from_vecs(vec![fixture("inherited-3p.pdf")]);
        // The fixture's pages inherit /Rotate 90.
        let pdf = rotate(&f, &[1, 0, 3]).unwrap();
        qpdf_check(&pdf);
        assert_eq!(rotations(&pdf), [180, 90, 0]);
        assert_eq!(rotations(&rotate(&f, &[2]).unwrap()), [270, 90, 90]);
    }

    #[test]
    fn keeps_document_entries() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let src = f.open(0).unwrap();
        let root_keys = |doc: &hayro_syntax::Pdf| {
            let root = doc
                .xref()
                .get::<hayro_syntax::object::Dict<'_>>(doc.xref().root_id())
                .unwrap();
            let mut keys: Vec<Vec<u8>> = root.keys().map(|k| k.to_vec()).collect();
            keys.sort();
            keys
        };
        let pdf = rotate(&f, &[1]).unwrap();
        let out = hayro_syntax::Pdf::new(pdf).unwrap();
        assert_eq!(root_keys(&out), root_keys(&src));
    }

    #[test]
    fn validates_input() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        assert_eq!(
            rotate(&f, &[0, 0, 1]),
            Err(Error::PageOutOfRange { page: 2, count: 2 })
        );
        assert_eq!(
            rotate(&Files::from_vecs(vec![fixture("encrypted-user.pdf")]), &[]),
            Err(Error::PasswordRequired { index: 0 })
        );
    }
}
