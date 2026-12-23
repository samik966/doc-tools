//! Split: one new PDF per group of pages. Also covers extracting and deleting
//! pages (a single group).

use crate::{Error, Files, Output, PageSpec};

/// Build one PDF per group of 0-based page indices, in the order given.
/// A page may appear in several groups, or twice in one.
///
/// Errors: [`Error::NoInput`] without a file, the file's open error,
/// [`Error::NoPages`] for no groups or an empty group, and
/// [`Error::PageOutOfRange`] for an index past the last page.
pub fn split(file: &Files, groups: &[Vec<usize>]) -> Result<Vec<Vec<u8>>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    if groups.is_empty() || groups.iter().any(Vec::is_empty) {
        return Err(Error::NoPages);
    }
    if let Some(&page) = groups.iter().flatten().find(|&&p| p >= count) {
        return Err(Error::PageOutOfRange { page, count });
    }
    Ok(groups
        .iter()
        .map(|group| {
            let specs: Vec<PageSpec> = group.iter().copied().map(PageSpec::from).collect();
            // Grown as needed: a part can be any share of the file. Every part
            // is held until all are done, so each drops its spare capacity.
            let mut out = Output::new();
            out.import_pages(&src, &specs);
            let mut part = out.finish();
            part.shrink_to_fit();
            part
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, page_count, qpdf_check};

    fn file(name: &str) -> Files {
        Files::from_vecs(vec![fixture(name)])
    }

    #[test]
    fn one_output_per_group_in_order() {
        let out = split(
            &file("inherited-3p.pdf"),
            &[vec![2, 0], vec![1], vec![1, 1]],
        )
        .unwrap();
        assert_eq!(out.len(), 3);
        for (pdf, pages) in out.iter().zip([2, 1, 2]) {
            qpdf_check(pdf);
            assert_eq!(page_count(pdf), pages);
        }
    }

    #[test]
    fn rejects_empty_and_out_of_range_selections() {
        let f = file("text-2p.pdf");
        assert_eq!(split(&f, &[]), Err(Error::NoPages));
        assert_eq!(split(&f, &[vec![0], vec![]]), Err(Error::NoPages));
        assert_eq!(
            split(&f, &[vec![0, 2]]),
            Err(Error::PageOutOfRange { page: 2, count: 2 })
        );
        assert_eq!(
            split(&Files::from_vecs(vec![]), &[vec![0]]),
            Err(Error::NoInput)
        );
    }

    #[test]
    fn reports_unreadable_input() {
        assert_eq!(
            split(&file("encrypted-user.pdf"), &[vec![0]]),
            Err(Error::PasswordRequired { index: 0 })
        );
        assert_eq!(
            split(&Files::from_vecs(vec![b"not a pdf".to_vec()]), &[vec![0]]),
            Err(Error::InvalidPdf { index: 0 })
        );
    }
}
