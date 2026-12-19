//! Document information the UI needs before running an operation.

use crate::{Error, Files};

/// Number of pages in the file.
///
/// Errors: [`Error::NoInput`] without a file, or the file's open error.
pub fn page_count(file: &Files) -> Result<usize, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    Ok(file.open(0)?.pages().len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::fixture;

    #[test]
    fn counts_pages() {
        assert_eq!(
            page_count(&Files::from_vecs(vec![fixture("inherited-3p.pdf")])),
            Ok(3)
        );
        assert_eq!(page_count(&Files::from_vecs(vec![])), Err(Error::NoInput));
        assert_eq!(
            page_count(&Files::from_vecs(vec![fixture("encrypted-user.pdf")])),
            Err(Error::PasswordRequired { index: 0 })
        );
    }
}
