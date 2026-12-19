//! Input files for every operation, opened without copying their bytes.

use crate::Error;
use hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use std::sync::Arc;

/// One or more PDF files held in a single buffer.
///
/// The web worker sends all files as one concatenated byte array plus their
/// lengths, so they cross into WASM memory with a single copy. Each file is
/// then a zero-copy view into that shared buffer.
pub struct Files {
    buf: Arc<Vec<u8>>,
    ranges: Vec<(usize, usize)>,
}

impl Files {
    /// Split `buf` into files of the given byte `lengths`.
    /// Lengths that run past the end are clamped (that file then fails to open).
    pub fn from_concatenated(buf: Vec<u8>, lengths: &[u32]) -> Self {
        let mut ranges = Vec::with_capacity(lengths.len());
        let mut start = 0usize;
        for &len in lengths {
            let end = start.saturating_add(len as usize).min(buf.len());
            ranges.push((start, end));
            start = end;
        }
        Self {
            buf: Arc::new(buf),
            ranges,
        }
    }

    /// Convenience for tests and native callers: one owned buffer per file.
    pub fn from_vecs(files: Vec<Vec<u8>>) -> Self {
        let lengths: Vec<u32> = files.iter().map(|f| f.len() as u32).collect();
        Self::from_concatenated(files.concat(), &lengths)
    }

    /// Number of files.
    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    /// Whether there are no files.
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Parse file `index`. PDFs with only an owner password (permissions)
    /// open fine; a user password yields [`Error::PasswordRequired`].
    pub fn open(&self, index: usize) -> Result<Pdf, Error> {
        self.open_with_password(index, "")
    }

    /// Parse file `index` with a user or owner password. A password that
    /// doesn't match yields [`Error::WrongPassword`].
    pub fn open_with_password(&self, index: usize, password: &str) -> Result<Pdf, Error> {
        let (start, end) = self
            .ranges
            .get(index)
            .copied()
            .ok_or(Error::InvalidPdf { index })?;
        let view = Arc::new(View {
            buf: Arc::clone(&self.buf),
            start,
            end,
        });
        Pdf::new_with_password(view, password).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) if password.is_empty() => {
                Error::PasswordRequired { index }
            }
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::WrongPassword,
            LoadPdfError::Decryption(_) => Error::UnsupportedEncryption { index },
            LoadPdfError::Invalid => Error::InvalidPdf { index },
        })
    }
}

/// A window into the shared buffer.
struct View {
    buf: Arc<Vec<u8>>,
    start: usize,
    end: usize,
}

impl AsRef<[u8]> for View {
    fn as_ref(&self) -> &[u8] {
        self.buf.get(self.start..self.end).unwrap_or_default()
    }
}

/// Rebuild groups sent across the wasm boundary as one flat list of page
/// indices plus each group's length.
///
/// Errors: [`Error::BadRequest`] when the lengths don't add up to the list.
pub fn groups_from_flat(pages: &[u32], lengths: &[u32]) -> Result<Vec<Vec<usize>>, Error> {
    let mut rest = pages;
    let mut groups = Vec::with_capacity(lengths.len());
    for &len in lengths {
        let (group, tail) = rest
            .split_at_checked(len as usize)
            .ok_or(Error::BadRequest)?;
        groups.push(group.iter().map(|&p| p as usize).collect());
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(Error::BadRequest);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_from_flat_checks_lengths() {
        assert_eq!(
            groups_from_flat(&[2, 0, 1], &[2, 1]),
            Ok(vec![vec![2, 0], vec![1]])
        );
        assert_eq!(groups_from_flat(&[0], &[2]), Err(Error::BadRequest));
        assert_eq!(groups_from_flat(&[0, 1], &[1]), Err(Error::BadRequest));
    }
}
