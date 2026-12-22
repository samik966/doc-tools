//! Reading ZIP archives (the OPC package of a .docx): the central directory,
//! then entries on demand, stored or deflated.

use crate::Error;

/// Largest part inflated, unless the part is stored at near that size
/// already (a large photo). Real documents' XML is a few MB at most.
const MAX_PART: usize = 32 << 20;
/// Most bytes inflated from one archive, all parts together, beyond twice
/// the archive's size: a small file that inflates without end (a zip bomb)
/// stops here, while a large file of photos, which barely compress, reads whole.
const MAX_TOTAL: usize = 64 << 20;
/// How far a part may outgrow its compressed size past the fixed limits.
const GROWTH: usize = 2;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_DIRECTORY: u32 = 0x0605_4b50;
const OLE_SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(
        data.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    method: usize,
    encrypted: bool,
    compressed: usize,
    size: usize,
    offset: usize,
}

/// A ZIP archive's directory, over the archive's bytes.
#[derive(Debug)]
pub struct Archive<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
    /// Bytes inflated so far.
    inflated: std::cell::Cell<usize>,
}

impl<'a> Archive<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self, Error> {
        if data.starts_with(&OLE_SIGNATURE) {
            return Err(Error::Legacy);
        }
        let entries = directory(data).ok_or(Error::NotDocx)?;
        Ok(Archive {
            data,
            entries,
            inflated: std::cell::Cell::new(0),
        })
    }

    /// The entry named `name` (case-insensitive, as OPC part names are), inflated.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
        else {
            return Ok(None);
        };
        if entry.encrypted {
            return Err(Error::NotDocx);
        }
        // The declared size can lie, so the inflate limit enforces it too.
        let total = MAX_TOTAL.saturating_add(self.data.len().saturating_mul(GROWTH));
        let part = MAX_PART.max(entry.compressed.saturating_mul(GROWTH));
        let limit = part.min(total.saturating_sub(self.inflated.get()));
        if entry.size > limit {
            return Err(Error::TooLarge);
        }
        let at = entry.offset;
        if u32_at(self.data, at) != Some(LOCAL_HEADER) {
            return Err(Error::NotDocx);
        }
        let start = at
            + 30
            + u16_at(self.data, at + 26).ok_or(Error::NotDocx)?
            + u16_at(self.data, at + 28).ok_or(Error::NotDocx)?;
        let raw = self
            .data
            .get(start..start + entry.compressed)
            .ok_or(Error::NotDocx)?;
        let part = match entry.method {
            0 if raw.len() <= limit => raw.to_vec(),
            0 => return Err(Error::TooLarge),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, limit).map_err(|e| {
                if matches!(e.status, miniz_oxide::inflate::TINFLStatus::HasMoreOutput) {
                    Error::TooLarge
                } else {
                    Error::NotDocx
                }
            })?,
            _ => return Err(Error::NotDocx),
        };
        self.inflated.set(self.inflated.get() + part.len());
        Ok(Some(part))
    }
}

/// Entries from the central directory, found through the end record.
fn directory(data: &[u8]) -> Option<Vec<Entry>> {
    // The end record is 22 bytes plus a comment of up to 64 KiB.
    let earliest = data.len().saturating_sub(22 + 0xFFFF);
    let end = (earliest..=data.len().checked_sub(22)?)
        .rev()
        .find(|&i| u32_at(data, i) == Some(END_OF_DIRECTORY))?;
    let count = u16_at(data, end + 10)?;
    let mut at = u32_at(data, end + 16)? as usize;
    let mut entries = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        if u32_at(data, at)? != CENTRAL_HEADER {
            return None;
        }
        let name_len = u16_at(data, at + 28)?;
        let name = String::from_utf8_lossy(data.get(at + 46..at + 46 + name_len)?).into_owned();
        entries.push(Entry {
            name,
            method: u16_at(data, at + 10)?,
            encrypted: u16_at(data, at + 8)? & 1 != 0,
            compressed: u32_at(data, at + 20)? as usize,
            size: u32_at(data, at + 24)? as usize,
            offset: u32_at(data, at + 42)? as usize,
        });
        at += 46 + name_len + u16_at(data, at + 30)? + u16_at(data, at + 32)?;
    }
    Some(entries)
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;

    /// A ZIP of stored entries (CRCs left at 0: the reader doesn't check them).
    pub(crate) fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        zip_with(files, false)
    }

    /// A ZIP of stored or deflated entries.
    fn zip_with(files: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let offset = out.len() as u32;
            let packed = if deflate {
                miniz_oxide::deflate::compress_to_vec(data, 6)
            } else {
                data.to_vec()
            };
            let data = &packed;
            let method = if deflate { 8 } else { 0 };
            let (size, name_len) = (
                (data.len() as u32).to_le_bytes(),
                (name.len() as u16).to_le_bytes(),
            );
            // Local header: signature, version, flags, method, time, date, CRC, sizes, name and extra lengths.
            out.extend_from_slice(&LOCAL_HEADER.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, method, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&size);
            out.extend_from_slice(&size);
            out.extend_from_slice(&name_len);
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            // Central header: as above after a "made by" version, then comment
            // length, disk, attributes and the local header's offset.
            central.extend_from_slice(&CENTRAL_HEADER.to_le_bytes());
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, method, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&size);
            central.extend_from_slice(&size);
            central.extend_from_slice(&name_len);
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let (start, count) = (out.len() as u32, (files.len() as u16).to_le_bytes());
        out.extend_from_slice(&central);
        out.extend_from_slice(&END_OF_DIRECTORY.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&count);
        out.extend_from_slice(&count);
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out
    }

    #[test]
    fn reads_stored_entries_case_insensitively() {
        let data = zip(&[
            ("word/document.xml", b"<doc/>"),
            ("[Content_Types].xml", b"<Types/>"),
        ]);
        let archive = Archive::open(&data).unwrap();
        assert_eq!(
            archive.read("WORD/document.xml").unwrap().unwrap(),
            b"<doc/>"
        );
        assert_eq!(archive.read("missing.xml").unwrap(), None);
    }

    #[test]
    fn stops_parts_that_inflate_past_the_limits() {
        let part = vec![b' '; 25 << 20];
        let big = vec![b' '; MAX_PART + 1];
        let data = zip_with(
            &[("a", &part), ("b", &part), ("c", &part), ("big", &big)],
            true,
        );
        let archive = Archive::open(&data).unwrap();
        assert_eq!(archive.read("big").unwrap_err(), Error::TooLarge);
        assert!(archive.read("a").unwrap().is_some());
        assert!(archive.read("b").unwrap().is_some());
        assert_eq!(archive.read("c").unwrap_err(), Error::TooLarge);
    }

    #[test]
    fn reads_large_parts_that_barely_compress() {
        // Photos: past the fixed limits, but no larger than the file holds.
        let mut state = 0x2545_f491_u32;
        let photo: Vec<u8> = (0..=MAX_PART)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let data = zip_with(&[("a", &photo), ("b", &photo), ("c", &photo)], true);
        let archive = Archive::open(&data).unwrap();
        for name in ["a", "b", "c"] {
            assert_eq!(archive.read(name).unwrap().unwrap().len(), photo.len());
        }
    }

    #[test]
    fn tells_legacy_documents_from_other_files() {
        assert_eq!(
            Archive::open(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0]).unwrap_err(),
            Error::Legacy
        );
        assert_eq!(
            Archive::open(b"%PDF-1.7 not a zip").unwrap_err(),
            Error::NotDocx
        );
    }
}
