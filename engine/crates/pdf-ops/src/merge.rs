//! Merge: all pages of every input, in input order.

use crate::{Error, Files, Output, PageSpec};

/// Combine every page of every file, in the order given.
///
/// Errors: [`Error::NoInput`] for zero files, or the first file that fails to open.
pub fn merge(files: &Files) -> Result<Vec<u8>, Error> {
    if files.is_empty() {
        return Err(Error::NoInput);
    }
    let mut out = Output::with_capacity(crate::import::room_for(files.total_size()));
    for index in 0..files.len() {
        let src = files.open(index)?;
        let all: Vec<PageSpec> = (0..src.pages().len()).map(PageSpec::from).collect();
        out.import_pages(&src, &all);
    }
    Ok(out.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, page_count, qpdf_check};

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
    fn garbage_is_invalid() {
        let files = Files::from_vecs(vec![b"not a pdf".to_vec()]);
        assert_eq!(merge(&files), Err(Error::InvalidPdf { index: 0 }));
    }

    #[test]
    fn no_input() {
        assert_eq!(merge(&Files::from_vecs(vec![])), Err(Error::NoInput));
    }
}
