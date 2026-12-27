//! Split: one new PDF per group of pages. Also covers extracting and deleting
//! pages (a single group).

use crate::{Error, Files, NamedDests, Output, PageLabels, PageSpec};

/// Build one PDF per group of 0-based page indices, in the order given.
/// A page may appear in several groups, or twice in one.
///
/// Each part keeps the bookmarks that lead to its pages, with the headings
/// above them, the form fields with a widget on them, and its pages' page
/// labels.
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
    let dests = NamedDests::new(&src);
    let labels = PageLabels::new(&src);
    Ok(groups
        .iter()
        .map(|group| {
            let specs: Vec<PageSpec> = group.iter().copied().map(PageSpec::from).collect();
            // Grown as needed: a part can be any share of the file. Every part
            // is held until all are done, so each drops its spare capacity.
            let mut out = Output::new();
            let mut importer = out.importer(&src);
            importer.bookmarks_and_forms(&dests, &labels);
            importer.pages(&specs);
            importer.finish();
            let mut part = out.finish();
            part.shrink_to_fit();
            part
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        fields, fixture, link_targets, navigable, outline, page_count, qpdf_check,
    };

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
    fn keeps_the_bookmarks_and_fields_of_each_part() {
        let parts = split(
            &Files::from_vecs(vec![navigable()]),
            &[vec![0], vec![1, 2], vec![2]],
        )
        .unwrap();
        for part in &parts {
            qpdf_check(part);
        }
        let titles = |pdf: &[u8]| -> Vec<(usize, String, Option<usize>)> { outline(pdf) };
        let row = |d: usize, t: &str, p: Option<usize>| (d, t.to_string(), p);
        // Page 1: "Two" leads elsewhere and has nothing below it here.
        assert_eq!(
            titles(&parts[0]),
            [row(0, "One", Some(0)), row(0, "Web", None)]
        );
        assert_eq!(fields(&parts[0]), [("name".to_string(), 0)]);
        // The link's named page isn't in the part.
        assert_eq!(link_targets(&parts[0], 0), [None]);
        assert_eq!(
            titles(&parts[1]),
            [
                row(0, "Two", Some(0)),
                row(1, "Two.One", Some(1)),
                row(0, "Web", None)
            ]
        );
        assert_eq!(fields(&parts[1]), [("choice".to_string(), 2)]);
        // Page 3 alone: "Two" stays as the heading, without its page.
        assert_eq!(
            titles(&parts[2]),
            [
                row(0, "Two", None),
                row(1, "Two.One", Some(0)),
                row(0, "Web", None)
            ]
        );
        assert_eq!(fields(&parts[2]), [("choice".to_string(), 1)]);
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
