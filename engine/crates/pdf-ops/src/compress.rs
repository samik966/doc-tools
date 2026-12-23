//! Lossless compression in two steps.
//!
//! 1. [`rewrite`] copies the document through the importer, which drops
//!    unused objects and earlier revisions of incrementally updated files.
//! 2. [`Repack`] reads that output and writes it again with PDF 1.5 object
//!    streams and a cross-reference stream. The caller deflates the data
//!    [`Repack::into_deflate`] lists: streams stored without a filter,
//!    streams whose filters only pack bytes (ASCIIHex, ASCII85, Flate without
//!    a predictor), decoded, and the object streams' contents.
//!    [`Repack::assemble`] keeps each new encoding only where it is smaller.
//!
//! Deflating is left to the caller so that the browser's native
//! `CompressionStream` can do it, instead of a deflate encoder in the wasm.
//! Images, fonts with parameters and anything not decoded strictly stay as
//! they are; lossy picture compression replaces pictures in step 1
//! (`pictures.rs`, ADR 0012).

use crate::pictures::Replacement;
use crate::{Error, Files, Output, PageSpec};
use hayro_syntax::object::ObjectIdentifier;
use hayro_syntax::object::{Array, Dict, String as SrcString};
use hayro_syntax::reader::{Reader, ReaderExt};
use std::borrow::Cow;
use std::collections::HashMap;

/// Copy the whole document: unused objects and earlier revisions go.
///
/// Errors: [`Error::NoInput`] and the file's open error.
pub fn rewrite(file: &Files) -> Result<Vec<u8>, Error> {
    rewrite_with(file, &HashMap::new())
}

/// [`rewrite`], with pictures replaced by their new JPEGs (lossy compression,
/// see [`crate::Pictures::rewrite`]).
///
/// Errors: as [`rewrite`].
pub(crate) fn rewrite_with(
    file: &Files,
    pictures: &HashMap<ObjectIdentifier, Replacement>,
) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let specs: Vec<PageSpec> = (0..src.pages().len()).map(PageSpec::from).collect();
    // Without replaced pictures the copy is about the file's size; with
    // them it can be a small part of it, so it grows as needed.
    let mut out = if pictures.is_empty() {
        Output::sized_for(file.size(0))
    } else {
        Output::new()
    };
    let mut importer = out.importer(&src);
    importer.catalog();
    importer.replace(pictures);
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// Objects per object stream: a balance between compression and how much a
/// reader must inflate to reach one object.
const PER_OBJECT_STREAM: usize = 100;
const FLATE: &[u8] = b"/Filter/FlateDecode";
/// Streams shorter than this aren't worth a deflate: the filter entry and
/// zlib's header and checksum take most of what it could save.
const MIN_DEFLATE: usize = 64;
/// Largest decoded stream re-encoded, and the most decoded data held at once.
const MAX_RECODE: usize = 32 << 20;
const MAX_RECODE_TOTAL: usize = 128 << 20;

/// A document written by [`Output`], split into its objects.
#[derive(Debug)]
pub struct Repack<'a> {
    streams: Vec<StreamObject<'a>>,
    /// Other objects as `(number, body)`, by number.
    plain: Vec<(u32, &'a [u8])>,
    /// The trailer's `/Root`, `/Info` and `/ID` entries, ready to write.
    trailer: Vec<u8>,
    /// PDF/A-1 (ISO 19005-1, PDF 1.4): no object or cross-reference streams.
    classic: bool,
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
    /// under `dict_rest` without its `/Filter`. `decoded` is empty once
    /// handed out, or when the plan came from [`Repack::parse_planned`].
    Recode {
        decoded: Vec<u8>,
        dict_rest: Vec<u8>,
    },
}

impl<'a> Repack<'a> {
    /// Split a document written by [`Output::finish`]: a classic
    /// cross-reference table and objects in pdf-writer's compact layout.
    /// Streams with byte-packing filters are decoded.
    ///
    /// Errors: [`Error::BadRequest`] for anything else.
    pub fn parse(pdf: &'a [u8]) -> Result<Self, Error> {
        parse(pdf, None).ok_or(Error::BadRequest)
    }

    /// Split the same document again without decoding anything: the streams
    /// numbered in `recoded` (from [`Repack::recoded`]) are re-encoded.
    ///
    /// Errors: [`Error::BadRequest`] for another layout or a stream number
    /// that can't be re-encoded.
    pub fn parse_planned(pdf: &'a [u8], recoded: &[u32]) -> Result<Self, Error> {
        parse(pdf, Some(recoded)).ok_or(Error::BadRequest)
    }

    /// Numbers of the streams whose decoded data replaces their encoding.
    pub fn recoded(&self) -> Vec<u32> {
        self.streams
            .iter()
            .filter(|s| matches!(s.plan, Plan::Recode { .. }))
            .map(|s| s.id)
            .collect()
    }

    /// Data to deflate (zlib), in order: each deflatable stream's data, then
    /// each object stream's contents. Decoded data is moved out, not copied.
    pub fn into_deflate(self) -> Vec<Cow<'a, [u8]>> {
        let mut out =
            Vec::with_capacity(self.streams.len() + self.plain.len() / PER_OBJECT_STREAM + 1);
        for s in self.streams {
            match s.plan {
                Plan::Keep => {}
                Plan::Deflate => out.push(Cow::Borrowed(s.data)),
                Plan::Recode { decoded, .. } => out.push(Cow::Owned(decoded)),
            }
        }
        if !self.classic {
            let groups = self.plain.chunks(PER_OBJECT_STREAM);
            out.extend(groups.map(|group| Cow::Owned(object_stream(group).1)));
        }
        out
    }

    /// Write the document with `deflated`, one zlib stream per item of
    /// [`Repack::into_deflate`]: with object streams and a cross-reference
    /// stream, or for PDF/A-1 with plain objects and a classic table.
    ///
    /// Errors: [`Error::BadRequest`] when `deflated` has the wrong length.
    pub fn assemble(&self, deflated: &[&[u8]]) -> Result<Vec<u8>, Error> {
        let groups: Vec<&[(u32, &[u8])]> = if self.classic {
            Vec::new()
        } else {
            self.plain.chunks(PER_OBJECT_STREAM).collect()
        };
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

        let objects = self.streams.len() + self.plain.len();
        let bodies: usize = self.streams.iter().map(|s| s.data.len()).sum::<usize>()
            + self.plain.iter().map(|(_, b)| b.len()).sum::<usize>();
        let mut out = Vec::with_capacity(bodies + 64 * objects + 64);
        out.extend_from_slice(if self.classic {
            b"%PDF-1.4\n%\x80\x80\x80\x80\n"
        } else {
            b"%PDF-1.7\n%\x80\x80\x80\x80\n"
        });
        // Cross-reference entries by object number: (type, field 2, field 3).
        let size = self.max_id as usize + groups.len() + if self.classic { 1 } else { 2 };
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
        if self.classic {
            for (id, body) in &self.plain {
                set(&mut xref, *id, (1, out.len(), 0));
                out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
                out.extend_from_slice(body);
                out.extend_from_slice(b"\nendobj\n");
            }
            return Ok(self.classic_table(out, &xref));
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
        let mut dict = format!("/Type/XRef/Size {size}/W[1 {width} 2]").into_bytes();
        dict.extend_from_slice(&self.trailer);
        dict.extend_from_slice(b">>");
        write_stream(&mut out, xref_id as u32, (&table, b"", &dict));
        out.extend_from_slice(format!("startxref\n{xref_offset}\n%%EOF\n").as_bytes());
        Ok(out)
    }

    /// A classic cross-reference table and trailer after `out`.
    fn classic_table(&self, mut out: Vec<u8>, xref: &[(u8, usize, u16)]) -> Vec<u8> {
        let at = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", xref.len()).as_bytes());
        for &(kind, offset, generation) in xref {
            let flag = if kind == 1 { 'n' } else { 'f' };
            out.extend_from_slice(format!("{offset:010} {generation:05} {flag}\r\n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<</Size {}", xref.len()).as_bytes());
        out.extend_from_slice(&self.trailer);
        out.extend_from_slice(format!(">>\nstartxref\n{at}\n%%EOF\n").as_bytes());
        out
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

fn parse<'a>(pdf: &'a [u8], planned: Option<&[u32]>) -> Option<Repack<'a>> {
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
    let trailer = trailer(rest.get(count * 20..)?.strip_prefix(b"trailer\n")?)?;

    // Objects are contiguous. Each ends at the first `\nendobj\n` that is
    // followed by another object or the table: string or stream data can't
    // fake that, since objects don't overlap. `offsets` is in object-number
    // order, so the lists below are too.
    let starts: std::collections::HashSet<usize> = offsets.iter().map(|&(o, _)| o).collect();
    let (mut streams, mut plain) = (Vec::new(), Vec::new());
    let mut classic = false;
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
                classic |= declares_pdfa1(&stream);
                match planned {
                    Some(ids) if ids.contains(&id) => {
                        stream.plan = Plan::Recode {
                            decoded: Vec::new(),
                            dict_rest: recodable(&stream)?.0,
                        }
                    }
                    Some(_) => {}
                    None => {
                        if matches!(stream.plan, Plan::Keep) {
                            stream.plan = recode(&stream, &mut budget);
                        }
                    }
                }
                streams.push(stream);
            }
            None => plain.push((id, body)),
        }
    }
    if let Some(ids) = planned {
        let recoded = streams
            .iter()
            .filter(|s| matches!(s.plan, Plan::Recode { .. }))
            .count();
        if recoded != ids.len() {
            return None;
        }
    }
    let max_id = offsets.iter().map(|&(_, id)| id).max()?;
    Some(Repack {
        streams,
        plain,
        trailer,
        classic,
        max_id,
    })
}

/// `/Root`, `/Info` and `/ID` of a classic trailer, written compactly.
fn trailer(bytes: &[u8]) -> Option<Vec<u8>> {
    let dict = Reader::new(bytes).read_without_context::<Dict<'_>>()?;
    let root = dict.get_ref(b"Root")?;
    let mut out = format!("/Root {} 0 R", root.obj_number);
    if let Some(info) = dict.get_ref(b"Info") {
        out.push_str(&format!("/Info {} 0 R", info.obj_number));
    }
    if let Some(id) = dict.get::<Array<'_>>(b"ID") {
        out.push_str("/ID[");
        for part in id.iter::<SrcString<'_>>() {
            out.push('<');
            for b in part.as_bytes().iter() {
                out.push_str(&format!("{b:02X}"));
            }
            out.push('>');
        }
        out.push(']');
    }
    Some(out.into_bytes())
}

/// `<</Length n…>>\nstream\n<n bytes>`, as pdf-writer writes streams.
fn stream_object(id: u32, body: &[u8]) -> Option<StreamObject<'_>> {
    let after = body.strip_prefix(b"<</Length ")?;
    let (length, used) = number(after)?;
    let data_start = body.len().checked_sub(length)?;
    let data = body.get(data_start..)?;
    let dict_end = body.get(..data_start)?.strip_suffix(b"\nstream\n")?.len();
    let dict_rest = body.get(10 + used..dict_end)?;
    let keep = data.len() < MIN_DEFLATE
        || mentions_any(dict_rest, &[b"Filter", b"DecodeParms", b"F"])
        || is_xmp(dict_rest);
    Some(StreamObject {
        id,
        dict_rest,
        data,
        plan: if keep { Plan::Keep } else { Plan::Deflate },
    })
}

/// XMP metadata, left unfiltered so that it stays readable (PDF/A requires it).
fn is_xmp(dict: &[u8]) -> bool {
    mentions_any(dict, &[b"Metadata", b"XML"])
}

/// XMP that declares PDF/A-1: `pdfaid:part` 1, as an attribute or element.
fn declares_pdfa1(s: &StreamObject<'_>) -> bool {
    is_xmp(s.dict_rest)
        && [
            &b"pdfaid:part=\"1\""[..],
            b"pdfaid:part='1'",
            b"pdfaid:part>1<",
        ]
        .iter()
        .any(|p| s.data.windows(p.len()).any(|w| w == *p))
}

/// The dictionary without its `/Filter`, and the filters, for a stream that
/// may be decoded: only byte-packing filters, no parameters, no external
/// data, not an image (re-encoding pixels rarely pays), not XMP.
fn recodable(s: &StreamObject<'_>) -> Option<(Vec<u8>, Vec<Filter>)> {
    let dict = s.dict_rest;
    if s.data.len() < MIN_DEFLATE
        || is_xmp(dict)
        || mentions_any(dict, &[b"DecodeParms", b"F", b"Image", b"FFilter"])
    {
        return None;
    }
    let (rest, names) = filter_entry(dict)?;
    let filters = names
        .iter()
        .map(|n| match *n {
            b"ASCIIHexDecode" | b"AHx" => Some(Filter::Hex),
            b"ASCII85Decode" | b"A85" => Some(Filter::A85),
            b"FlateDecode" | b"Fl" => Some(Filter::Flate),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!filters.is_empty()).then_some((rest, filters))
}

#[derive(Debug, Clone, Copy)]
enum Filter {
    Hex,
    A85,
    Flate,
}

/// [`Plan::Recode`] when every filter decodes strictly (damaged data stays
/// as stored, for readers that recover more) within `budget`.
fn recode(s: &StreamObject<'_>, budget: &mut usize) -> Plan {
    let Some((dict_rest, filters)) = recodable(s) else {
        return Plan::Keep;
    };
    let limit = MAX_RECODE.min(*budget);
    let mut data = Cow::Borrowed(s.data);
    for filter in filters {
        let decoded = match filter {
            Filter::Hex => ascii_hex(&data),
            Filter::A85 => ascii85(&data),
            Filter::Flate => {
                miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&data, limit).ok()
            }
        };
        match decoded {
            Some(d) if d.len() <= limit => data = Cow::Owned(d),
            _ => return Plan::Keep,
        }
    }
    *budget -= data.len();
    Plan::Recode {
        decoded: data.into_owned(),
        dict_rest,
    }
}

/// ASCIIHexDecode up to its required `>` (ISO 32000-1 §7.4.2).
fn ascii_hex(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high = None;
    for &b in data {
        let digit = match b {
            b'>' => {
                out.extend(high.map(|h: u8| h << 4));
                return Some(out);
            }
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ if b.is_ascii_whitespace() || b == 0 => continue,
            _ => return None,
        };
        match high.take() {
            Some(h) => out.push(h << 4 | digit),
            None => high = Some(digit),
        }
    }
    None
}

/// ASCII85Decode up to its required `~>` (ISO 32000-1 §7.4.3).
fn ascii85(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 5 * 4);
    let (mut group, mut n) = (0u64, 0usize);
    let mut bytes = data.iter();
    while let Some(&b) = bytes.next() {
        match b {
            b'~' => {
                if bytes.next() != Some(&b'>') || n == 1 {
                    return None;
                }
                if n > 0 {
                    for _ in n..5 {
                        group = group * 85 + 84;
                    }
                    let word = u32::try_from(group).ok()?.to_be_bytes();
                    out.extend_from_slice(word.get(..n - 1)?);
                }
                return Some(out);
            }
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group = group * 85 + u64::from(b - b'!');
                n += 1;
                if n == 5 {
                    out.extend_from_slice(&u32::try_from(group).ok()?.to_be_bytes());
                    (group, n) = (0, 0);
                }
            }
            _ if b.is_ascii_whitespace() || b == 0 => {}
            _ => return None,
        }
    }
    None
}

/// `dict_rest` without its `/Filter` entry, and the filter names, as
/// pdf-writer writes them: a name or an array of names. `None` unless there
/// is exactly one such entry.
fn filter_entry(dict: &[u8]) -> Option<(Vec<u8>, Vec<&[u8]>)> {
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
    let names = value
        .get(..len)?
        .split(|&b| b == b'/')
        .skip(1)
        .map(|n| n.split(|&b| is_delimiter(b)).next().unwrap_or_default())
        .collect();
    let mut out = dict.get(..start)?.to_vec();
    out.extend_from_slice(value.get(len..)?);
    Some((out, names))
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
        let pdf = two_steps(&clean, deflate);
        (clean, pdf)
    }

    /// The two calls the worker makes, with `deflate` in between.
    fn two_steps(clean: &[u8], deflate: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
        let repack = Repack::parse(clean).unwrap();
        let recoded = repack.recoded();
        let deflated: Vec<Vec<u8>> = repack.into_deflate().iter().map(|d| deflate(d)).collect();
        let refs: Vec<&[u8]> = deflated.iter().map(Vec::as_slice).collect();
        let repack = Repack::parse_planned(clean, &recoded).unwrap();
        repack.assemble(&refs).unwrap()
    }

    /// A one-page document whose page content is object 4.
    fn with_content(content: &str) -> Vec<u8> {
        crate::test_util::build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
            content,
        ])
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
        assert_eq!(repack.recoded(), [4]);
        // The content stream and one object stream; the image stays.
        let blobs = repack.into_deflate();
        assert_eq!(blobs.len(), 2);
        assert_eq!(blobs[0].as_ref(), content.as_bytes());
        let pdf = two_steps(&clean, zlib_stored);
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
        let (rest, names) = filter_entry(b"/Type/X/Filter/FlateDecode/N 3>>").unwrap();
        assert_eq!(
            (rest.as_slice(), names),
            (&b"/Type/X/N 3>>"[..], vec![&b"FlateDecode"[..]])
        );
        let (rest, names) = filter_entry(b"/Filter[/A85 /Fl]>>").unwrap();
        assert_eq!(
            (rest.as_slice(), names),
            (&b">>"[..], vec![&b"A85"[..], b"Fl"])
        );
        assert_eq!(filter_entry(b"/Filter/A/T(/Filter)>>"), None);
        assert_eq!(filter_entry(b"/Filter 5 0 R>>"), None);
        assert_eq!(filter_entry(b"/Type/X>>"), None);
    }

    #[test]
    fn decodes_strictly() {
        assert_eq!(ascii_hex(b"48 65\n6c6C6>").as_deref(), Some(&b"Hell`"[..]));
        assert_eq!(ascii_hex(b"4865"), None, "no end marker");
        assert_eq!(ascii_hex(b"48x5>"), None);
        assert_eq!(
            ascii85(b"87cURD]j7BEbo7~>").as_deref(),
            Some(&b"Hello world"[..])
        );
        assert_eq!(ascii85(b"z~>").as_deref(), Some(&[0u8; 4][..]));
        assert_eq!(ascii85(b"87cURD]j7BEbo7"), None, "no end marker");
        assert_eq!(ascii85(b"87cU RD]j7\nBEW~>"), Some(b"Hello wor".to_vec()));
        assert_eq!(ascii85(b"8~>"), None, "a single final digit");
        assert_eq!(ascii85(b"s8W-\"~>"), None, "over 2^32");
    }

    #[test]
    fn keeps_streams_that_do_not_decode_cleanly() {
        let content = "0 0 m 100 100 l S ".repeat(8);
        let mut zlib = zlib_stored(content.as_bytes());
        // Damaged: the checksum no longer matches.
        let last = zlib.len() - 1;
        zlib[last] ^= 1;
        let src = rebuild_with_stream(&src_template(&zlib), &zlib);
        let clean = rewrite(&Files::from_vecs(vec![src])).unwrap();
        assert!(Repack::parse(&clean).unwrap().recoded().is_empty());

        // Over the budget: kept, and nothing is held.
        let good = zlib_stored(content.as_bytes());
        let src = rebuild_with_stream(&src_template(&good), &good);
        let clean = rewrite(&Files::from_vecs(vec![src])).unwrap();
        let repack = Repack::parse(&clean).unwrap();
        assert_eq!(repack.recoded(), [4]);
        let s = repack.streams.iter().find(|s| s.id == 4).unwrap();
        let mut budget = content.len() - 1;
        assert!(matches!(recode(s, &mut budget), Plan::Keep));
        assert_eq!(budget, content.len() - 1);
    }

    fn src_template(data: &[u8]) -> Vec<u8> {
        with_content(&format!(
            "<< /Length {} /Filter /FlateDecode >>\nstream\n",
            data.len()
        ))
    }

    /// `src` from [`with_content`] with an unfinished stream object 4: put
    /// `data` and `endstream` in, then rebuild the table.
    fn rebuild_with_stream(src: &[u8], data: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(src);
        let open = text.find("4 0 obj").unwrap();
        let head_end = open + text[open..].find("stream\n").unwrap() + 7;
        let mut objects: Vec<Vec<u8>> = Vec::new();
        for n in 1..=3 {
            let start = text.find(&format!("{n} 0 obj")).unwrap();
            let end = start + text[start..].find("endobj").unwrap() + 6;
            objects.push(src[start..end].to_vec());
        }
        let mut stream = src[open..head_end].to_vec();
        stream.extend_from_slice(data);
        stream.extend_from_slice(b"\nendstream\nendobj");
        objects.push(stream);
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for o in &objects {
            offsets.push(out.len());
            out.extend_from_slice(o);
            out.push(b'\n');
        }
        let at = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes(),
        );
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn keeps_xmp_unfiltered_and_pdfa1_classic() {
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" pdfaid:part="1" pdfaid:conformance="B"/></rdf:RDF></x:xmpmeta>"#;
        let src = crate::test_util::build_with_trailer(
            &[
                "<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
                "<< /Type /Page /Parent 2 0 R >>",
                &format!(
                    "<< /Length {} /Subtype /XML >>\nstream\n{xmp}\nendstream",
                    xmp.len()
                ),
            ],
            "/ID [<00112233> <00112233>] ",
        );
        let clean = rewrite(&Files::from_vecs(vec![src])).unwrap();
        let pdf = two_steps(&clean, |_| vec![0x78]);
        qpdf_check(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains(xmp), "XMP stays unfiltered");
        assert!(!text.contains("/ObjStm") && !text.contains("/XRef"));
        assert!(text.contains("/ID[<00112233><00112233>]"));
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
        // A stream that wasn't recoded can't be named as one.
        assert_eq!(
            Repack::parse_planned(&clean, &[1]).unwrap_err(),
            Error::BadRequest
        );
        assert_eq!(bytes_for(255), 1);
        assert_eq!(bytes_for(256), 2);
    }
}
