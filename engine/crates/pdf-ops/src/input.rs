//! Input files for every operation, opened without copying their bytes.

use crate::Error;
use hayro_syntax::object::{Dict, ObjectIdentifier, Stream};
use hayro_syntax::reader::{Reader, ReaderExt};
use hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use std::sync::Arc;

/// One or more PDF files held in a single buffer.
///
/// The web worker sends all files as one concatenated byte array plus their
/// lengths, so they cross into WASM memory with a single copy. Each file is
/// then a zero-copy view into that shared buffer.
#[cfg_attr(test, derive(Clone))]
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

    /// Size of file `index` in bytes, 0 past the end.
    pub(crate) fn size(&self, index: usize) -> usize {
        self.ranges
            .get(index)
            .map_or(0, |&(start, end)| end - start)
    }

    /// About how much of file `index` its `kept` pages out of `total` take,
    /// never more than the whole file: a repeated page reuses its objects.
    pub(crate) fn page_share(&self, index: usize, kept: usize, total: usize) -> usize {
        (self.size(index) / total.max(1)).saturating_mul(kept.min(total))
    }

    /// Size of all files together, in bytes.
    pub(crate) fn total_size(&self) -> usize {
        self.ranges.iter().map(|&(start, end)| end - start).sum()
    }

    /// Whether file `index` contains `needle` anywhere in its bytes.
    pub(crate) fn mentions(&self, index: usize, needle: &[u8]) -> bool {
        self.ranges
            .get(index)
            .and_then(|&(start, end)| self.buf.get(start..end))
            .is_some_and(|data| data.windows(needle.len()).any(|w| w == needle))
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

/// Parts of `buf`, back to back, of the given `lengths`.
///
/// Errors: [`Error::BadRequest`] when the lengths don't add up to `buf`.
pub fn split_flat<'b>(buf: &'b [u8], lengths: &[u32]) -> Result<Vec<&'b [u8]>, Error> {
    let mut rest = buf;
    let mut parts = Vec::with_capacity(lengths.len());
    for &len in lengths {
        let (part, tail) = rest
            .split_at_checked(len as usize)
            .ok_or(Error::BadRequest)?;
        parts.push(part);
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(Error::BadRequest);
    }
    Ok(parts)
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

/// The last revision's trailer dictionary: after the `trailer` keyword of a
/// classic cross-reference table, or a cross-reference stream's dictionary.
pub(crate) fn trailer(src: &Pdf) -> Option<Dict<'_>> {
    let data: &[u8] = src.data().as_ref();
    let at = data.windows(9).rposition(|w| w == b"startxref")?;
    let mut r = Reader::new(data.get(at + 9..)?);
    r.skip_white_spaces();
    let offset = usize::try_from(r.read_without_context::<i64>()?).ok()?;
    let table = data.get(offset..)?;
    if table.starts_with(b"xref") {
        let at = table.windows(7).position(|w| w == b"trailer")?;
        let mut r = Reader::new(table.get(at + 7..)?);
        r.skip_white_spaces();
        return r.read_without_context::<Dict<'_>>();
    }
    let mut r = Reader::new(table);
    let number = u32::try_from(r.read_without_context::<i64>()?).ok()?;
    r.skip_white_spaces();
    let generation = i32::try_from(r.read_without_context::<i64>()?).ok()?;
    let stream = src
        .xref()
        .get::<Stream<'_>>(ObjectIdentifier::new(number, generation))?;
    Some(stream.dict().clone())
}

/// The file is encrypted: its last trailer names `/Encrypt`. When the
/// trailer can't be found (the parser rebuilt a damaged cross-reference
/// table), any `/Encrypt` key in the file counts.
pub(crate) fn is_encrypted(pdf: &Pdf) -> bool {
    match trailer(pdf) {
        Some(t) => t.contains_key(b"Encrypt"),
        None => {
            let data: &[u8] = pdf.data().as_ref();
            data.windows(8).any(|w| w == b"/Encrypt")
        }
    }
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

    #[test]
    fn page_share_never_exceeds_the_file() {
        let files = Files::from_vecs(vec![vec![0; 1000]]);
        assert_eq!(files.page_share(0, 1, 4), 250);
        // Five copies of a one-page file reuse the same objects.
        assert_eq!(files.page_share(0, 5, 1), 1000);
        assert_eq!(files.page_share(0, usize::MAX, 1), 1000);
        assert_eq!(files.page_share(1, 1, 1), 0);
    }
}
