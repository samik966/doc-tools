//! Merge: all pages of every input, in input order.

use crate::{Error, Files, NamedDests, Output, PageLabels, PageSpec};

/// Combine every page of every file, in the order given.
///
/// Each file's bookmarks follow the previous file's, and its form fields
/// come along; a field whose name an earlier file took gets a numbered one
/// (`name_2`), so the two don't share a value. Each page keeps its page
/// label; a file without labels counts its own pages from 1.
///
/// Errors: [`Error::NoInput`] for zero files, or the first file that fails to open.
pub fn merge(files: &Files) -> Result<Vec<u8>, Error> {
    if files.is_empty() {
        return Err(Error::NoInput);
    }
    let mut out = Output::sized_for(files.total_size());
    for index in 0..files.len() {
        let src = files.open(index)?;
        let all: Vec<PageSpec> = (0..src.pages().len()).map(PageSpec::from).collect();
        let dests = NamedDests::new(&src);
        let labels = PageLabels::new(&src);
        let mut importer = out.importer(&src);
        importer.bookmarks_and_forms(&dests, &labels);
        importer.pages(&all);
        importer.finish();
    }
    Ok(out.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        fields, fixture, link_targets, navigable, outline, page_count, qpdf_check,
    };

    fn run(names: &[&str]) -> Result<Vec<u8>, Error> {
        merge(&Files::from_vecs(
            names.iter().map(|n| fixture(n)).collect(),
        ))
    }

    #[test]
    fn merges_pages_in_order() {
        let out = run(&["text-2p.pdf", "inherited-3p.pdf"]).unwrap();
        assert_eq!(page_count(&out), 5);
        qpdf_check(&out);
    }

    #[test]
    fn same_file_twice_is_valid() {
        let out = run(&["text-2p.pdf", "text-2p.pdf"]).unwrap();
        assert_eq!(page_count(&out), 4);
        qpdf_check(&out);
    }

    #[test]
    fn resolves_inherited_attributes() {
        let out = run(&["inherited-3p.pdf"]).unwrap();
        qpdf_check(&out);
        let pdf = hayro_syntax::Pdf::new(out).unwrap();
        for page in pdf.pages().iter() {
            let raw = page.raw();
            assert!(raw.contains_key(b"Resources"));
            assert!(raw.contains_key(b"MediaBox"));
            assert_eq!(raw.get::<i32>(b"Rotate"), Some(90));
        }
    }

    #[test]
    fn reads_xref_streams_and_broken_xref() {
        let out = run(&["xref-stream.pdf", "broken-xref.pdf"]).unwrap();
        assert_eq!(page_count(&out), 4);
        qpdf_check(&out);
    }

    #[test]
    fn owner_password_only_opens_and_output_is_unencrypted() {
        let out = run(&["encrypted-owner.pdf"]).unwrap();
        assert_eq!(page_count(&out), 2);
        assert!(!out.windows(8).any(|w| w == b"/Encrypt"));
        qpdf_check(&out);
    }

    #[test]
    fn user_password_is_reported_with_file_number() {
        assert_eq!(
            run(&["text-2p.pdf", "encrypted-user.pdf"]),
            Err(Error::PasswordRequired { index: 1 })
        );
    }

    #[test]
    fn keeps_each_files_bookmarks_and_forms() {
        let doc = navigable();
        let out = merge(&Files::from_vecs(vec![doc.clone(), doc])).unwrap();
        qpdf_check(&out);
        let one = [
            (0, "One", Some(0)),
            (0, "Two", Some(1)),
            (1, "Two.One", Some(2)),
            (0, "Web", None),
        ];
        let expected: Vec<(usize, String, Option<usize>)> = one
            .iter()
            .chain(&one)
            .enumerate()
            .map(|(i, &(depth, title, page))| {
                // The second copy's pages follow the first's three.
                let page = page.map(|p| if i < 4 { p } else { p + 3 });
                (depth, title.to_string(), page)
            })
            .collect();
        assert_eq!(outline(&out), expected);
        // The second file's fields don't take the first's values.
        let names: Vec<(String, usize)> =
            [("name", 0), ("choice", 2), ("name_2", 0), ("choice_2", 2)]
                .iter()
                .map(|&(n, k)| (n.to_string(), k))
                .collect();
        assert_eq!(fields(&out), names);
        // The named link leads to each copy's own page 2.
        assert_eq!(link_targets(&out, 0), [Some(1)]);
        assert_eq!(link_targets(&out, 3), [Some(4)]);
    }

    #[test]
    fn garbage_is_invalid() {
        let files = Files::from_vecs(vec![b"not a pdf".to_vec()]);
        assert_eq!(merge(&files), Err(Error::InvalidPdf { index: 0 }));
    }

    #[test]
    fn no_input() {
        assert_eq!(merge(&Files::from_vecs(vec![])), Err(Error::NoInput));
    }
}
