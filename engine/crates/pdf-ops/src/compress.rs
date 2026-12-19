//! Lossless compression in two steps.
//!
//! 1. [`rewrite`] copies the document through the importer, which drops
//!    unused objects and earlier revisions of incrementally updated files.
//! 2. [`Repack`] reads that output and writes it again with PDF 1.5 object
//!    streams and a cross-reference stream. The caller deflates the data
//!    [`Repack::to_deflate`] lists: streams stored without a filter, streams
//!    whose filters only pack bytes (ASCII85, LZW, Flate without a
//!    predictor, …), decoded, and the object streams' contents.
//!    [`Repack::assemble`] keeps each new encoding only where it is smaller.
//!
//! Deflating is left to the caller so that the browser's native
//! `CompressionStream` can do it, instead of a deflate encoder in the wasm.
//! Nothing is decoded or re-encoded: images and fonts stay as they are.

use crate::{Error, Files, Output, PageSpec};
use std::borrow::Cow;

/// Copy the whole document: unused objects and earlier revisions go.
///
/// Errors: [`Error::NoInput`] and the file's open error.
pub fn rewrite(file: &Files) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let specs: Vec<PageSpec> = (0..src.pages().len()).map(PageSpec::from).collect();
    let mut out = Output::new();
    let mut importer = out.importer(&src);
    importer.catalog();
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// Objects per object stream: a balance between compression and how much a
/// reader must inflate to reach one object.
const PER_OBJECT_STREAM: usize = 100;
const FLATE: &[u8] = b"/Filter/FlateDecode";
/// Largest decoded stream re-encoded, and the most decoded data held at once.
const MAX_RECODE: usize = 32 << 20;
const MAX_RECODE_TOTAL: usize = 128 << 20;

/// A document written by [`Output`], split into its objects.
#[derive(Debug)]
pub struct Repack<'a> {
    streams: Vec<StreamObject<'a>>,
    /// Other objects as `(number, body)`, by number.
    plain: Vec<(u32, &'a [u8])>,
    root: u32,
    info: Option<u32>,
    /// Highest object number in use.
    max_id: u32,
}

#[derive(Debug)]
struct StreamObject<'a> {
    id: u32,
    /// The dictionary after its leading `/Length` entry, including `>>`.
    dict_rest: &'a [u8],
    data: &'a [u8],
    plan: Plan,
}

/// What a stream may become.
#[derive(Debug)]
enum Plan {
    Keep,
    /// Stored without a filter: deflate `data`.
    Deflate,
    /// Filters that only pack bytes: deflate the decoded data instead,
    /// under `dict_rest` without its `/Filter`.
    Recode {
        decoded: Vec<u8>,
        dict_rest: Vec<u8>,
    },
}

impl<'a> Repack<'a> {
    /// Split a document written by [`Output::finish`]: a classic
    /// cross-reference table and objects in pdf-writer's compact layout.
    ///
    /// Errors: [`Error::BadRequest`] for anything else.
    pub fn parse(pdf: &'a [u8]) -> Result<Self, Error> {
        parse(pdf).ok_or(Error::BadRequest)
    }

    /// Data to deflate (zlib), in order: each deflatable stream's data, then
    /// each object stream's contents.
    pub fn to_deflate(&self) -> Vec<Cow<'a, [u8]>> {
        let streams = self.streams.iter().filter_map(|s| match &s.plan {
            Plan::Keep => None,
            Plan::Deflate => Some(Cow::Borrowed(s.data)),
            Plan::Recode { decoded, .. } => Some(Cow::Owned(decoded.clone())),
        });
        let object_streams = self
            .plain
            .chunks(PER_OBJECT_STREAM)
            .map(|group| Cow::Owned(object_stream(group).1));
        streams.chain(object_streams).collect()
    }

    /// Write the document with object streams, a cross-reference stream and
    /// `deflated`: one zlib stream per item of [`Repack::to_deflate`].
    ///
    /// Errors: [`Error::BadRequest`] when `deflated` has the wrong length.
    pub fn assemble(&self, deflated: &[&[u8]]) -> Result<Vec<u8>, Error> {
        let groups: Vec<&[(u32, &[u8])]> = self.plain.chunks(PER_OBJECT_STREAM).collect();
        let deflatable = self
            .streams
            .iter()
            .filter(|s| !matches!(s.plan, Plan::Keep))
            .count();
        if deflated.len() != deflatable + groups.len() {
            return Err(Error::BadRequest);
        }
        let (for_streams, for_groups) = deflated.split_at(deflatable);
        let mut for_streams = for_streams.iter();

        let mut out = b"%PDF-1.7\n%\x80\x80\x80\x80\n".to_vec();
        // Cross-reference entries by object number: (type, field 2, field 3).
        let size = self.max_id as usize + groups.len() + 2;
        let mut xref = vec![(0u8, 0usize, 0u16); size];
        if let Some(first) = xref.first_mut() {
            *first = (0, 0, 65535);
        }

        for s in &self.streams {
            set(&mut xref, s.id, (1, out.len(), 0));
            let original = (s.data, &b""[..], s.dict_rest);
            let choice = match &s.plan {
                Plan::Keep => original,
                Plan::Deflate => smaller(
                    original,
                    for_streams.next().map(|p| (*p, FLATE, s.dict_rest)),
                ),
                Plan::Recode { dict_rest, .. } => smaller(
                    original,
                    for_streams
                        .next()
                        .map(|p| (*p, FLATE, dict_rest.as_slice())),
                ),
            };
            write_stream(&mut out, s.id, choice);
        }
        for (i, (group, packed)) in groups.iter().zip(for_groups).enumerate() {
            let id = self.max_id + 1 + i as u32;
            let (first, contents) = object_stream(group);
            set(&mut xref, id, (1, out.len(), 0));
            let dict = format!("/Type/ObjStm/N {}/First {first}>>", group.len());
            let original = (contents.as_slice(), &b""[..], dict.as_bytes());
            write_stream(
                &mut out,
                id,
                smaller(original, Some((*packed, FLATE, dict.as_bytes()))),
            );
            for (index, (obj, _)) in group.iter().enumerate() {
                set(&mut xref, *obj, (2, id as usize, index as u16));
            }
        }

        let xref_id = size - 1;
        let xref_offset = out.len();
        set(&mut xref, xref_id as u32, (1, xref_offset, 0));
        let width = bytes_for(xref_offset.max(size));
        let mut table = Vec::with_capacity(size * (3 + width));
        for (kind, field2, field3) in xref {
            table.push(kind);
            let bytes = field2.to_be_bytes();
            table.extend_from_slice(bytes.get(bytes.len() - width..).unwrap_or(&bytes));
            table.extend_from_slice(&field3.to_be_bytes());
        }
        let info = self
            .info
            .map(|i| format!("/Info {i} 0 R"))
            .unwrap_or_default();
        let dict = format!(
            "/Type/XRef/Size {size}/W[1 {width} 2]/Root {} 0 R{info}>>",
            self.root
        );
        write_stream(&mut out, xref_id as u32, (&table, b"", dict.as_bytes()));
        out.extend_from_slice(format!("startxref\n{xref_offset}\n%%EOF\n").as_bytes());
        Ok(out)
    }
}

fn set(xref: &mut [(u8, usize, u16)], id: u32, entry: (u8, usize, u16)) {
    if let Some(slot) = xref.get_mut(id as usize) {
        *slot = entry;
    }
}

/// Smallest byte width that holds `n`.
fn bytes_for(n: usize) -> usize {
    (1..std::mem::size_of::<usize>())
        .find(|&w| n >> (8 * w) == 0)
        .unwrap_or(std::mem::size_of::<usize>())
}

/// An object stream's `/First` offset and contents: the header of object
/// numbers and offsets, then the bodies (ISO 32000-1 §7.5.7).
fn object_stream(group: &[(u32, &[u8])]) -> (usize, Vec<u8>) {
    let mut header = String::new();
    let mut offset = 0;
    for (id, body) in group {
        header.push_str(&format!("{id} {offset} "));
        offset += body.len() + 1;
    }
    header.push('\n');
    let mut contents = header.into_bytes();
    let first = contents.len();
    for (_, body) in group {
        contents.extend_from_slice(body);
        contents.push(b'\n');
    }
    (first, contents)
}

/// A stream as written: data, filter entry, rest of the dictionary.
type Encoding<'e> = (&'e [u8], &'e [u8], &'e [u8]);

/// The encoding that writes fewer bytes; `a` on a tie.
fn smaller<'e>(a: Encoding<'e>, b: Option<Encoding<'e>>) -> Encoding<'e> {
    let size = |(data, filter, rest): Encoding<'_>| data.len() + filter.len() + rest.len();
    match b {
        Some(b) if size(b) < size(a) => b,
        _ => a,
    }
}

fn write_stream(out: &mut Vec<u8>, id: u32, (data, filter, dict_rest): Encoding<'_>) {
    out.extend_from_slice(format!("{id} 0 obj\n<</Length {}", data.len()).as_bytes());
    out.extend_from_slice(filter);
    out.extend_from_slice(dict_rest);
    out.extend_from_slice(b"\nstream\n");
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream\nendobj\n");
}

fn parse(pdf: &[u8]) -> Option<Repack<'_>> {
    // For the filters and decoded data of streams that may be re-encoded.
    let doc = hayro_syntax::Pdf::new(pdf.to_vec()).ok()?;
    let mut budget = MAX_RECODE_TOTAL;
    // startxref, then the offset of the `xref` keyword.
    let at = rfind(pdf, b"startxref")?;
    let xref_at: usize = number(pdf.get(at + 9..)?)?.0;
    let mut rest = pdf.get(xref_at..)?.strip_prefix(b"xref\n0 ")?;
    let (count, used) = number(rest)?;
    rest = rest.get(used..)?.strip_prefix(b"\n")?;

    // Fixed 20-byte entries: "oooooooooo ggggg n\r\n".
    let mut offsets = Vec::new();
    for id in 0..count {
        let entry = rest.get(id * 20..id * 20 + 20)?;
        if entry.get(17) == Some(&b'n') {
            offsets.push((number(entry)?.0, u32::try_from(id).ok()?));
        }
    }
    let trailer = rest.get(count * 20..)?.strip_prefix(b"trailer\n")?;
    let root = reference(trailer, b"/Root ")?;
    let info = reference(trailer, b"/Info ");

    // Objects are contiguous. Each ends at the first `\nendobj\n` that is
    // followed by another object or the table: string or stream data can't
    // fake that, since objects don't overlap. `offsets` is in object-number
    // order, so the lists below are too.
    let starts: std::collections::HashSet<usize> = offsets.iter().map(|&(o, _)| o).collect();
    let (mut streams, mut plain) = (Vec::new(), Vec::new());
    for &(start, id) in &offsets {
        let head = format!("{id} 0 obj\n");
        let object = pdf.get(start..xref_at)?.strip_prefix(head.as_bytes())?;
        let end = object
            .windows(8)
            .enumerate()
            .filter(|(_, w)| *w == b"\nendobj\n")
            .map(|(i, _)| i)
            .find(|&i| {
                let next = start + head.len() + i + 8;
                next == xref_at || starts.contains(&next)
            })?;
        let body = object.get(..end)?;
        match body.strip_suffix(b"\nendstream") {
            Some(body) => {
                let mut stream = stream_object(id, body)?;
                if matches!(stream.plan, Plan::Keep) {
                    stream.plan = recode(&doc, &stream, &mut budget);
                }
                streams.push(stream);
            }
            None => plain.push((id, body)),
        }
    }
    let max_id = offsets.iter().map(|&(_, id)| id).max()?;
    Some(Repack {
        streams,
        plain,
        root,
        info,
        max_id,
    })
}

/// `<</Length n…>>\nstream\n<n bytes>`, as pdf-writer writes streams.
fn stream_object(id: u32, body: &[u8]) -> Option<StreamObject<'_>> {
    let after = body.strip_prefix(b"<</Length ")?;
    let (length, used) = number(after)?;
    let data_start = body.len().checked_sub(length)?;
    let data = body.get(data_start..)?;
    let dict_end = body.get(..data_start)?.strip_suffix(b"\nstream\n")?.len();
    let dict_rest = body.get(10 + used..dict_end)?;
    Some(StreamObject {
        id,
        dict_rest,
        data,
        plan: if mentions_any(dict_rest, &[b"Filter", b"DecodeParms", b"F", b"Metadata"]) {
            Plan::Keep
        } else {
            Plan::Deflate
        },
    })
}

/// [`Plan::Recode`] for a stream whose filters only pack bytes, if its
/// decoded data fits in `budget`; otherwise [`Plan::Keep`].
fn recode(doc: &hayro_syntax::Pdf, s: &StreamObject<'_>, budget: &mut usize) -> Plan {
    use hayro_syntax::object::{Array, Name, ObjectIdentifier, Stream};
    // No predictors or other parameters, no external data, not an image
    // (re-encoding pixels rarely pays), not XMP (left readable).
    let dict = s.dict_rest;
    if mentions_any(
        dict,
        &[b"DecodeParms", b"F", b"Image", b"Metadata", b"FFilter"],
    ) {
        return Plan::Keep;
    }
    let Some(stream) = doc.xref().get::<Stream<'_>>(ObjectIdentifier::new(s.id, 0)) else {
        return Plan::Keep;
    };
    let names: Vec<Vec<u8>> = match stream.dict().get::<Name<'_>>(b"Filter") {
        Some(name) => vec![name.as_ref().to_vec()],
        None => stream
            .dict()
            .get::<Array<'_>>(b"Filter")
            .map(|a| a.iter::<Name<'_>>().map(|n| n.as_ref().to_vec()).collect())
            .unwrap_or_default(),
    };
    // Filters that only pack bytes, with their abbreviations (ISO 32000-1 §7.4).
    let packs_bytes = names.iter().all(|n| {
        matches!(
            n.as_slice(),
            b"ASCIIHexDecode"
                | b"AHx"
                | b"ASCII85Decode"
                | b"A85"
                | b"LZWDecode"
                | b"LZW"
                | b"FlateDecode"
                | b"Fl"
                | b"RunLengthDecode"
                | b"RL"
        )
    });
    let filters = names;
    let Some(dict_rest) = without_filter(dict) else {
        return Plan::Keep;
    };
    if filters.is_empty() || !packs_bytes {
        return Plan::Keep;
    }
    match stream.decoded() {
        Ok(decoded) if decoded.len() <= MAX_RECODE.min(*budget) => {
            *budget -= decoded.len();
            Plan::Recode {
                decoded: decoded.into_owned(),
                dict_rest,
            }
        }
        _ => Plan::Keep,
    }
}

/// `dict_rest` without its `/Filter` entry, as pdf-writer writes one: a
/// name or an array of names. `None` unless there is exactly one.
fn without_filter(dict: &[u8]) -> Option<Vec<u8>> {
    let key = b"/Filter";
    let mut found = dict
        .windows(key.len())
        .enumerate()
        .filter(|(_, w)| w == key);
    let (start, _) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let value = dict.get(start + key.len()..)?;
    let len = match value.first()? {
        b'/' => {
            1 + value
                .get(1..)?
                .iter()
                .take_while(|b| !is_delimiter(**b))
                .count()
        }
        b'[' => 1 + value.iter().position(|&b| b == b']')?,
        _ => return None,
    };
    let mut out = dict.get(..start)?.to_vec();
    out.extend_from_slice(value.get(len..)?);
    Some(out)
}

fn is_delimiter(b: u8) -> bool {
    b" \t\r\n\x0c\0()<>[]{}/%".contains(&b)
}

/// Whether a name token `/name` (followed by a delimiter) appears anywhere.
/// It may also match inside a string: then a stream is wrongly kept as is,
/// which is the safe side.
fn mentions_any(dict: &[u8], names: &[&[u8]]) -> bool {
    dict.split(|&b| b == b'/').skip(1).any(|token| {
        names.iter().any(|name| {
            token
                .strip_prefix(*name)
                .is_some_and(|rest| rest.first().is_none_or(|b| is_delimiter(*b)))
        })
    })
}

/// A decimal number at the start of `s` (after spaces) and the bytes used.
fn number(s: &[u8]) -> Option<(usize, usize)> {
    let skip = s.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let digits = s
        .get(skip..)?
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let text = std::str::from_utf8(s.get(skip..skip + digits)?).ok()?;
    Some((text.parse().ok()?, skip + digits))
}

/// The object number of `key n 0 R` in a dictionary.
fn reference(dict: &[u8], key: &[u8]) -> Option<u32> {
    let at = dict.windows(key.len()).position(|w| w == key)?;
    u32::try_from(number(dict.get(at + key.len()..)?)?.0).ok()
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, page_count, qpdf_check};

    /// zlib with stored blocks: valid `/FlateDecode` data, without an encoder.
    fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut chunks = data.chunks(65_535).peekable();
        if chunks.peek().is_none() {
            out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
        }
        while let Some(chunk) = chunks.next() {
            let len = chunk.len() as u16;
            out.push(u8::from(chunks.peek().is_none()));
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        out.extend_from_slice(&((b << 16) | a).to_be_bytes());
        out
    }

    fn repack(file: &str, deflate: impl Fn(&[u8]) -> Vec<u8>) -> (Vec<u8>, Vec<u8>) {
        let clean = rewrite(&Files::from_vecs(vec![fixture(file)])).unwrap();
        let repack = Repack::parse(&clean).unwrap();
        let deflated: Vec<Vec<u8>> = repack.to_deflate().iter().map(|d| deflate(d)).collect();
        let refs: Vec<&[u8]> = deflated.iter().map(Vec::as_slice).collect();
        let pdf = repack.assemble(&refs).unwrap();
        (clean, pdf)
    }

    #[test]
    fn packs_objects_into_object_streams() {
        for file in [
            "text-2p.pdf",
            "inherited-3p.pdf",
            "xref-stream.pdf",
            "broken-xref.pdf",
        ] {
            let (clean, pdf) = repack(file, zlib_stored);
            qpdf_check(&pdf);
            assert_eq!(page_count(&pdf), page_count(&clean), "{file}");
            let text = String::from_utf8_lossy(&pdf);
            assert!(text.contains("/Type/ObjStm"), "{file}");
            assert!(text.contains("/Type/XRef"), "{file}");
            assert!(!text.contains("\nxref\n"), "{file}");
        }
    }

    #[test]
    fn keeps_content_and_metadata() {
        let (clean, pdf) = repack("text-2p.pdf", zlib_stored);
        let a = hayro_syntax::Pdf::new(clean).unwrap();
        let b = hayro_syntax::Pdf::new(pdf).unwrap();
        for (pa, pb) in a.pages().iter().zip(b.pages().iter()) {
            assert_eq!(pa.page_stream(), pb.page_stream());
        }
        assert_eq!(a.metadata().title, b.metadata().title);
        assert_eq!(a.metadata().producer, b.metadata().producer);
    }

    #[test]
    fn keeps_a_deflated_copy_only_when_smaller() {
        // Stored blocks are always larger: every stream stays as it was.
        let (clean, pdf) = repack("inherited-3p.pdf", zlib_stored);
        let flate = |pdf: &[u8]| String::from_utf8_lossy(pdf).matches("/FlateDecode").count();
        assert_eq!(flate(&pdf), flate(&clean));
        // A "deflater" that shrinks everything: every deflatable stream and
        // every object stream takes it (and the file is no longer valid).
        let (_, pdf) = repack("inherited-3p.pdf", |_| vec![0x78]);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Type/ObjStm/N"));
        assert!(text.contains("/Filter/FlateDecode/Type/ObjStm"));
    }

    #[test]
    fn recodes_byte_packing_filters_only() {
        let content = "0 0 m 100 100 l S 0 0 m 100 100 l S";
        let hex: String = content.bytes().map(|b| format!("{b:02X}")).collect();
        let hex_stream = format!(
            "<< /Length {} /Filter /ASCIIHexDecode >>\nstream\n{hex}>\nendstream",
            hex.len() + 1
        );
        let image = "<< /Length 3 /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode >>\nstream\n000\nendstream";
        let src = crate::test_util::build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /I 5 0 R >> >> >>",
            &hex_stream,
            image,
        ]);
        let clean = rewrite(&Files::from_vecs(vec![src])).unwrap();
        let repack = Repack::parse(&clean).unwrap();
        // The content stream and one object stream; the image stays.
        let blobs = repack.to_deflate();
        assert_eq!(blobs.len(), 2);
        assert_eq!(blobs[0].as_ref(), content.as_bytes());
        let deflated: Vec<Vec<u8>> = blobs.iter().map(|b| zlib_stored(b)).collect();
        let refs: Vec<&[u8]> = deflated.iter().map(Vec::as_slice).collect();
        let pdf = repack.assemble(&refs).unwrap();
        qpdf_check(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(
            text.matches("/ASCIIHexDecode").count(),
            1,
            "only the image keeps it"
        );
        let doc = hayro_syntax::Pdf::new(pdf).unwrap();
        assert_eq!(
            doc.pages().first().unwrap().page_stream(),
            Some(content.as_bytes())
        );
    }

    #[test]
    fn removes_the_filter_entry() {
        assert_eq!(
            without_filter(b"/Type/X/Filter/FlateDecode/N 3>>").as_deref(),
            Some(&b"/Type/X/N 3>>"[..])
        );
        assert_eq!(
            without_filter(b"/Filter[/A85/Fl]>>").as_deref(),
            Some(&b">>"[..])
        );
        assert_eq!(without_filter(b"/Filter/A/T(/Filter)>>"), None);
        assert_eq!(without_filter(b"/Type/X>>"), None);
    }

    #[test]
    fn finds_deflatable_streams() {
        assert!(!mentions_any(
            b"/Type/XObject/Subtype/Form>>",
            &[b"Filter", b"F"]
        ));
        assert!(mentions_any(b"/Filter/FlateDecode>>", &[b"Filter"]));
        assert!(mentions_any(b"/F(file.txt)>>", &[b"F"]));
        assert!(!mentions_any(b"/FFilter/X>>", &[b"Filter", b"F"]));
        assert!(mentions_any(
            b"/Type/Metadata/Subtype/XML>>",
            &[b"Metadata"]
        ));
    }

    #[test]
    fn rejects_other_layouts_and_counts() {
        assert_eq!(
            Repack::parse(&fixture("xref-stream.pdf")).unwrap_err(),
            Error::BadRequest
        );
        let clean = rewrite(&Files::from_vecs(vec![fixture("text-2p.pdf")])).unwrap();
        let repack = Repack::parse(&clean).unwrap();
        assert_eq!(repack.assemble(&[]), Err(Error::BadRequest));
        assert_eq!(bytes_for(255), 1);
        assert_eq!(bytes_for(256), 2);
    }
}
