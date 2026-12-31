//! What redaction needs of a font (ISO 32000-1, 9.2.4, 9.6 to 9.7): how
//! its strings split into codes, each code's exact advance, and how far
//! its glyphs reach above and below the baseline. Fonts whose codes or
//! widths can't be read exactly are unknown: their glyphs can't be told
//! apart, so text in them is never cut.

use super::lex::{Operand, Ops};
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};

#[derive(Debug)]
pub(super) struct Metrics {
    kind: Kind,
    /// Above and below the baseline, per unit of font size.
    pub(super) ascent: f32,
    pub(super) descent: f32,
    /// How the glyphs run (9.7.4.3).
    pub(super) writing: Writing,
    /// How far left and right of its origin a glyph may paint, per unit
    /// of size, besides its advance: Type 3 glyphs paint anywhere in the
    /// font's box.
    pub(super) reach: (f32, f32),
    /// Glyphs may paint anywhere: a Type 3 font that can't be measured.
    pub(super) anywhere: bool,
}

/// Which way a font writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Writing {
    Across,
    /// Down the page: never measured here, and its glyphs run along a
    /// column, not a line.
    Down,
    /// Either: a CMap built on one not read here.
    Unknown,
}

#[derive(Debug)]
enum Kind {
    /// One byte per code: widths from `first`, `missing` past them (none
    /// without `/MissingWidth`: viewers may take the font program's), and
    /// glyph space to text space.
    Simple {
        first: u32,
        widths: Vec<f32>,
        missing: Option<f32>,
        scale: f32,
    },
    /// Codes by code space ranges, CIDs by `cids` (none for Identity),
    /// widths by CID ranges, sorted.
    Cid {
        codespace: Vec<(Vec<u8>, Vec<u8>)>,
        cids: Option<Vec<CidRange>>,
        widths: Vec<(u32, u32, f32)>,
        default: f32,
    },
    Unknown,
}

/// One code of a string.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Code {
    pub(super) len: usize,
    /// Advance in text space, per unit of font size.
    pub(super) width: f32,
    /// A single-byte code 32, which word spacing applies to.
    pub(super) space: bool,
}

/// Above and below the baseline, per unit of size, for a font whose
/// glyphs aren't measured: generous, so that nothing near is missed.
const UNKNOWN: (f32, f32) = (1.5, -0.5);

impl Metrics {
    pub(super) fn unknown() -> Self {
        Self {
            kind: Kind::Unknown,
            ascent: UNKNOWN.0,
            descent: UNKNOWN.1,
            writing: Writing::Across,
            reach: (0.0, 0.0),
            anywhere: false,
        }
    }

    /// Metrics of glyphs that may paint anywhere.
    pub(super) fn anywhere() -> Self {
        Self {
            anywhere: true,
            ..Self::unknown()
        }
    }

    pub(super) fn read(font: &Dict<'_>) -> Self {
        let subtype = font.get::<Name<'_>>(b"Subtype");
        if subtype.as_deref() == Some(b"Type0") {
            let writing = writing(font);
            if writing != Writing::Across {
                return Self {
                    writing,
                    ..Self::unknown()
                };
            }
        }
        match subtype.as_deref() {
            Some(b"Type0") => composite(font),
            Some(b"Type3") => type3(font).or_else(|| Some(Self::anywhere())),
            _ => simple(font),
        }
        .unwrap_or_else(Metrics::unknown)
    }

    /// The first code of `bytes`; none when the font is unknown or the
    /// bytes don't form a code.
    pub(super) fn code(&self, bytes: &[u8]) -> Option<Code> {
        match &self.kind {
            Kind::Simple {
                first,
                widths,
                missing,
                scale,
            } => {
                let code = u32::from(*bytes.first()?);
                let width = code
                    .checked_sub(*first)
                    .and_then(|i| widths.get(i as usize))
                    .copied()
                    .or(*missing)?;
                Some(Code {
                    len: 1,
                    width: width * scale,
                    space: code == 32,
                })
            }
            Kind::Cid {
                codespace,
                cids,
                widths,
                default,
            } => {
                let len = code_length(codespace, bytes)?;
                let code = bytes
                    .get(..len)?
                    .iter()
                    .fold(0u32, |v, &b| v << 8 | u32::from(b));
                let cid = match cids {
                    None => code,
                    Some(ranges) => {
                        let key = keyed(len, code);
                        find(ranges, key)
                            .map(|&(lo, _, start)| {
                                start.saturating_add(u32::try_from(key - lo).unwrap_or(u32::MAX))
                            })
                            .unwrap_or(0)
                    }
                };
                let width = find(widths, cid).map_or(*default, |r| r.2);
                Some(Code {
                    len,
                    width: width / 1000.0,
                    space: len == 1 && code == 32,
                })
            }
            Kind::Unknown => None,
        }
    }
}

/// The range of sorted, non-overlapping `ranges` holding `value`.
fn find<K: Copy + Ord, T>(ranges: &[(K, K, T)], value: K) -> Option<&(K, K, T)> {
    let end = ranges.partition_point(|r| r.0 <= value);
    ranges.get(..end)?.iter().rev().find(|r| value <= r.1)
}

/// The length of the code `bytes` start with (9.7.6.2): the shortest
/// code space range their first bytes fall in.
fn code_length(codespace: &[(Vec<u8>, Vec<u8>)], bytes: &[u8]) -> Option<usize> {
    (1..=4).find(|&n| {
        bytes.get(..n).is_some_and(|prefix| {
            codespace.iter().any(|(lo, hi)| {
                lo.len() == n
                    && prefix
                        .iter()
                        .zip(lo.iter().zip(hi))
                        .all(|(b, (l, h))| (l..=h).contains(&b))
            })
        })
    })
}

/// Ascent and descent of a font descriptor, per unit of size; defaults
/// for one without, and never less than a typical font's.
fn extent(descriptor: Option<&Dict<'_>>) -> (f32, f32) {
    let get = |key: &[u8]| descriptor.and_then(|d| d.get::<f32>(key));
    let bbox = descriptor.and_then(|d| d.get::<[f32; 4]>(b"FontBBox"));
    let ascent = get(b"Ascent")
        .filter(|a| *a > 0.0)
        .or(bbox.map(|b| b[3]))
        .unwrap_or(900.0);
    let descent = get(b"Descent")
        .filter(|d| *d < 0.0)
        .or(bbox.map(|b| b[1]))
        .unwrap_or(-250.0);
    ((ascent / 1000.0).max(0.75), (descent / 1000.0).min(-0.2))
}

/// A simple TrueType or Type 1 font: exact only with its `Widths`. The
/// standard 14 fonts may leave them out; those are unknown here.
fn simple(font: &Dict<'_>) -> Option<Metrics> {
    let widths = numbers(&font.get::<Array<'_>>(b"Widths")?)?;
    if widths.is_empty() {
        return None;
    }
    let descriptor = font.get::<Dict<'_>>(b"FontDescriptor");
    let missing = descriptor
        .as_ref()
        .and_then(|d| d.get::<f32>(b"MissingWidth"));
    let (ascent, descent) = extent(descriptor.as_ref());
    Some(Metrics {
        kind: Kind::Simple {
            first: first_char(font, widths.len())?,
            widths,
            missing,
            scale: 0.001,
        },
        ascent,
        descent,
        writing: Writing::Across,
        reach: (0.0, 0.0),
        anywhere: false,
    })
}

/// The code `/Widths` starts at: none when the range viewers read
/// them over differs (9.6.2): `FirstChar` or `LastChar` past
/// one byte, reversed, or fewer codes than widths.
fn first_char(font: &Dict<'_>, widths: usize) -> Option<u32> {
    let first = font.get::<u32>(b"FirstChar").unwrap_or(0);
    if first > 255 {
        return None;
    }
    if let Some(last) = font.get::<u32>(b"LastChar") {
        let span = last.checked_sub(first)? as usize + 1;
        if last > 255 || widths > span {
            return None;
        }
    }
    Some(first)
}

/// A Type 3 font: its glyph space is its `FontMatrix`, which must scale
/// without turning, slanting or moving.
fn type3(font: &Dict<'_>) -> Option<Metrics> {
    let [a, b, c, d, e, f] = font.get::<[f32; 6]>(b"FontMatrix")?;
    if b != 0.0 || c != 0.0 || e != 0.0 || f != 0.0 || a == 0.0 || d == 0.0 {
        return None;
    }
    let widths = numbers(&font.get::<Array<'_>>(b"Widths")?)?;
    // Glyphs paint anywhere in the box; without one, anywhere at all.
    let [x0, y0, x1, y1] = font.get::<[f32; 4]>(b"FontBBox")?;
    if x0 == x1 || y0 == y1 {
        return None;
    }
    let (y0, y1) = ((y0 * d).min(y1 * d), (y0 * d).max(y1 * d));
    let reach = ((x0 * a).min(x1 * a), (x0 * a).max(x1 * a));
    Some(Metrics {
        kind: Kind::Simple {
            first: first_char(font, widths.len())?,
            widths,
            missing: None,
            scale: a,
        },
        ascent: y1.max(0.75),
        descent: y0.min(-0.2),
        writing: Writing::Across,
        reach,
        anywhere: false,
    })
}

/// Which way a composite font writes: down with a predefined `-V` CMap
/// or an embedded one with `/WMode 1`, unknown with an embedded one
/// built on another.
fn writing(font: &Dict<'_>) -> Writing {
    let stream = match font.get::<Object<'_>>(b"Encoding") {
        Some(Object::Name(n)) if &*n == b"V" || n.ends_with(b"-V") => return Writing::Down,
        Some(Object::Stream(s)) => s,
        _ => return Writing::Across,
    };
    let dict = stream.dict();
    if dict.get::<i32>(b"WMode").is_some_and(|m| m != 0) {
        return Writing::Down;
    }
    let Ok(data) = super::page::strict(&stream) else {
        return Writing::Unknown;
    };
    let mut writing = if dict.contains_key(b"UseCMap") {
        Writing::Unknown
    } else {
        Writing::Across
    };
    for op in Ops::new(&data) {
        match op.name {
            b"usecmap" => writing = Writing::Unknown,
            b"def"
                if op.operands.first() == Some(&Operand::Name(b"WMode"))
                    && op.numbers::<1>().is_some_and(|[m]| m != 0.0) =>
            {
                return Writing::Down;
            }
            _ => {}
        }
    }
    writing
}

/// A composite font, written across: Identity-H, or an embedded CMap.
/// Other predefined CMaps map codes to CIDs by tables not read here.
fn composite(font: &Dict<'_>) -> Option<Metrics> {
    let (codespace, cids) = match font.get::<Object<'_>>(b"Encoding")? {
        Object::Name(n) if &*n == b"Identity-H" => (vec![(vec![0, 0], vec![0xff, 0xff])], None),
        Object::Stream(s) => embedded_cmap(&s)?,
        _ => return None,
    };
    let cid_font = font
        .get::<Array<'_>>(b"DescendantFonts")?
        .iter::<Dict<'_>>()
        .next()?;
    let (ascent, descent) = extent(cid_font.get::<Dict<'_>>(b"FontDescriptor").as_ref());
    Some(Metrics {
        kind: Kind::Cid {
            codespace,
            cids,
            widths: cid_widths(&cid_font)?,
            default: cid_font.get::<f32>(b"DW").unwrap_or(1000.0),
        },
        ascent,
        descent,
        writing: Writing::Across,
        reach: (0.0, 0.0),
        anywhere: false,
    })
}

type Codespace = Vec<(Vec<u8>, Vec<u8>)>;

/// Codes `first..=last` map to CIDs from `cid` on; codes are keyed by
/// their length too ([`keyed`]), as <41> and <0041> are different codes.
type CidRange = (u64, u64, u32);

/// A code of `len` bytes and `value`, as CID ranges are sorted by.
fn keyed(len: usize, value: u32) -> u64 {
    (len as u64) << 32 | u64::from(value)
}

/// Every item of `array` as a number; none when one isn't, as the widths
/// after it would be read against the wrong codes.
fn numbers(array: &Array<'_>) -> Option<Vec<f32>> {
    let mut out = Vec::new();
    let mut items = 0;
    for item in array.iter::<Object<'_>>() {
        let Object::Number(n) = item else {
            return None;
        };
        out.push(n.as_f32());
        items += 1;
    }
    (items == array.raw_iter().count()).then_some(out)
}

/// An embedded CMap's code space and CIDs (9.7.5.4): written across, and
/// not built on another (`usecmap`, `/UseCMap`), whose ranges it would need.
fn embedded_cmap(stream: &Stream<'_>) -> Option<(Codespace, Option<Vec<CidRange>>)> {
    let data = super::page::strict(stream).ok()?;
    let dict = stream.dict();
    if dict.get::<i32>(b"WMode").is_some_and(|m| m != 0) || dict.contains_key(b"UseCMap") {
        return None;
    }
    let mut codespace = Vec::new();
    let mut cids = Vec::new();
    for op in Ops::new(&data) {
        let strings = || {
            op.operands.iter().map(|o| match o {
                Operand::Str(s) => Some(s.as_slice()),
                _ => None,
            })
        };
        let value = |s: &[u8]| keyed(s.len(), s.iter().fold(0u32, |v, &b| v << 8 | u32::from(b)));
        match op.name {
            // Codes out of the ranges take a notdef CID not read here.
            b"usecmap" | b"endnotdefrange" | b"endnotdefchar" => return None,
            b"def" if op.operands.first() == Some(&Operand::Name(b"WMode")) => {
                if op.numbers::<1>().is_some_and(|[m]| m != 0.0) {
                    return None;
                }
            }
            b"endcodespacerange" => {
                // One that doesn't read leaves the codes unknown.
                let list: Vec<Option<&[u8]>> = strings().collect();
                if list.len() % 2 != 0 {
                    return None;
                }
                for pair in list.chunks_exact(2) {
                    let [Some(lo), Some(hi)] = pair else {
                        return None;
                    };
                    if lo.len() != hi.len() || !(1..=4).contains(&lo.len()) {
                        return None;
                    }
                    codespace.push((lo.to_vec(), hi.to_vec()));
                }
            }
            b"endcidrange" => {
                if op.operands.len() % 3 != 0 {
                    return None;
                }
                for triple in op.operands.chunks_exact(3) {
                    let [Operand::Str(lo), Operand::Str(hi), Operand::Number(cid)] = triple else {
                        return None;
                    };
                    if lo.len() != hi.len() {
                        return None;
                    }
                    cids.push((value(lo), value(hi), cid.max(0.0) as u32));
                }
            }
            b"endcidchar" => {
                if op.operands.len() % 2 != 0 {
                    return None;
                }
                for pair in op.operands.chunks_exact(2) {
                    let [Operand::Str(code), Operand::Number(cid)] = pair else {
                        return None;
                    };
                    let code = value(code);
                    cids.push((code, code, cid.max(0.0) as u32));
                }
            }
            _ => {}
        }
    }
    if codespace.is_empty() {
        return None;
    }
    cids.sort_by_key(|r| r.0);
    if !apart(&cids) || !apart_by_value(&cids, &codespace) {
        return None;
    }
    Some((codespace, Some(cids)))
}

/// A CIDFont's `W` widths (9.7.4.3), by CID range, sorted; none when the
/// array doesn't read.
fn cid_widths(font: &Dict<'_>) -> Option<Vec<(u32, u32, f32)>> {
    let mut ranges = Vec::new();
    let Some(w) = font.get::<Array<'_>>(b"W") else {
        return Some(ranges);
    };
    // One that doesn't resolve would shift the widths after it.
    let all: Vec<Object<'_>> = w.iter::<Object<'_>>().collect();
    if all.len() != w.raw_iter().count() {
        return None;
    }
    let mut items = all.into_iter();
    while let Some(first) = items.next() {
        let Object::Number(first) = first else {
            return None;
        };
        let first = u32::try_from(first.as_i64()).ok()?;
        match items.next()? {
            Object::Array(list) => {
                for (i, width) in numbers(&list)?.into_iter().enumerate() {
                    let cid = first.saturating_add(i as u32);
                    ranges.push((cid, cid, width));
                }
            }
            Object::Number(last) => {
                let last = u32::try_from(last.as_i64()).ok()?;
                let Some(Object::Number(width)) = items.next() else {
                    return None;
                };
                // Viewers skip a range that ends before it starts.
                if last >= first {
                    ranges.push((first, last, width.as_f32()));
                }
            }
            _ => return None,
        }
    }
    ranges.sort_by_key(|r| r.0);
    apart(&ranges).then_some(ranges)
}

/// Whether CID ranges don't overlap in value with ranges, or code
/// spaces, of codes of other lengths: viewers read codes by value alone.
fn apart_by_value(ranges: &[CidRange], codespace: &Codespace) -> bool {
    let number = |b: &[u8]| b.iter().fold(0u32, |v, &b| v << 8 | u32::from(b));
    for (lo, hi) in codespace {
        let (len, start, end) = (lo.len() as u64, number(lo), number(hi));
        let meets = ranges
            .iter()
            .any(|&(a, b, _)| a >> 32 != len && a as u32 <= end && b as u32 >= start);
        if meets {
            return false;
        }
    }
    let mut by_value: Vec<(u32, u32, u64)> = ranges
        .iter()
        .map(|&(lo, hi, _)| (lo as u32, hi as u32, lo >> 32))
        .collect();
    by_value.sort_unstable();
    // The furthest end so far, by code length.
    let mut reach = [None::<u32>; 5];
    for (lo, hi, len) in by_value {
        let other = reach
            .iter()
            .enumerate()
            .any(|(l, end)| l as u64 != len && end.is_some_and(|e| e >= lo));
        if other {
            return false;
        }
        if let Some(end) = reach.get_mut(len as usize) {
            *end = Some(end.map_or(hi, |e| e.max(hi)));
        }
    }
    true
}

/// Whether sorted `ranges` don't overlap: where they do, viewers differ
/// on which applies.
fn apart<K: Copy + Ord, T>(ranges: &[(K, K, T)]) -> bool {
    ranges.windows(2).all(|w| match w {
        [a, b] => a.1 < b.0,
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::build;

    /// Font object 2 of a document.
    fn with_font(font: &str, extra: &[&str], f: impl FnOnce(&Metrics)) {
        let mut objects = vec!["<< /Type /Catalog /Pages 3 0 R >>", font];
        objects.push("<< /Type /Pages /Kids [] /Count 0 >>");
        objects.extend_from_slice(extra);
        let pdf = hayro_syntax::Pdf::new(build(&objects)).unwrap();
        let dict = pdf
            .xref()
            .get::<Dict<'_>>(hayro_syntax::object::ObjectIdentifier::new(2, 0))
            .unwrap();
        f(&Metrics::read(&dict));
    }

    #[test]
    fn reads_simple_widths_and_leaves_standard_fonts_without_them_unknown() {
        with_font(
            "<< /Type /Font /Subtype /TrueType /FirstChar 32 /Widths [250 500] >>",
            &[],
            |m| {
                let space = m.code(b" ").unwrap();
                assert_eq!((space.width, space.space), (0.25, true));
                assert_eq!(m.code(b"!").unwrap().width, 0.5);
                // Past the widths, without /MissingWidth: unknown.
                assert_eq!(m.code(b"A"), None);
            },
        );
        with_font(
            "<< /Type /Font /Subtype /TrueType /FirstChar 32 /Widths [250] /FontDescriptor << /MissingWidth 600 >> >>",
            &[],
            |m| assert_eq!(m.code(b"A").unwrap().width, 0.6),
        );
        with_font(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            &[],
            |m| assert_eq!(m.code(b"A"), None),
        );
    }

    #[test]
    fn leaves_codes_of_a_cmap_with_entries_that_dont_read_unknown() {
        let cmap = crate::test_util::stream(
            "begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange \
             2 begincidrange <0000> <00FF> 0 <41> <0050> 500 endcidrange endcmap",
        );
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding 4 0 R /DescendantFonts [<< /Subtype /CIDFontType2 /DW 500 >>] >>",
            &[&cmap],
            |m| assert_eq!(m.code(&[0x00, 0x41]), None),
        );
    }

    #[test]
    fn leaves_cmaps_whose_ranges_meet_codes_of_other_lengths_unknown() {
        let cmap = crate::test_util::stream(
            "begincmap 2 begincodespacerange <01> <7F> <0000> <00FF> endcodespacerange \
             1 begincidrange <0041> <0050> 500 endcidrange endcmap",
        );
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding 4 0 R /DescendantFonts [<< /Subtype /CIDFontType2 /DW 500 >>] >>",
            &[&cmap],
            |m| assert_eq!(m.code(&[0x41]), None),
        );
    }

    #[test]
    fn skips_width_ranges_that_end_before_they_start() {
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /DW 1000 /W [10 5 300] >>] >>",
            &[],
            |m| assert_eq!(m.code(&[0, 10]).map(|c| c.width), Some(1.0)),
        );
    }

    #[test]
    fn leaves_fonts_whose_widths_viewers_read_over_other_ranges_unknown() {
        for range in [
            "/FirstChar 32 /LastChar 64",
            "/FirstChar 300 /FontDescriptor << /MissingWidth 600 >>",
            "/FirstChar 40 /LastChar 32",
        ] {
            with_font(
                &format!(
                    "<< /Type /Font /Subtype /TrueType {range} /Widths [{}] >>",
                    vec!["500"; 95].join(" ")
                ),
                &[],
                |m| assert_eq!(m.code(b"A"), None, "{range}"),
            );
        }
    }

    #[test]
    fn splits_codes_by_an_embedded_cmap() {
        let cmap = crate::test_util::stream(
            "begincmap 2 begincodespacerange <00> <7F> <8000> <FFFF> endcodespacerange \
             1 begincidrange <8000> <80FF> 100 endcidrange endcmap",
        );
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding 4 0 R /DescendantFonts [<< /Subtype /CIDFontType2 /DW 500 /W [101 [300]] >>] >>",
            &[&cmap],
            |m| {
                let one = m.code(&[0x41, 0x80]).unwrap();
                assert_eq!((one.len, one.width), (1, 0.5));
                // CID 101.
                let two = m.code(&[0x80, 0x01]).unwrap();
                assert_eq!((two.len, two.width), (2, 0.3));
            },
        );
    }

    #[test]
    fn leaves_fonts_unknown_whose_tables_dont_read_whole() {
        // A width that isn't a number would shift every width after it.
        for widths in ["[250 null 500]", "[250 /x 500]"] {
            with_font(
                &format!("<< /Type /Font /Subtype /TrueType /FirstChar 32 /Widths {widths} >>"),
                &[],
                |m| assert_eq!(m.code(b" "), None),
            );
        }
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /W [3 [700 null]] >>] >>",
            &[],
            |m| assert_eq!(m.code(&[0, 3]), None),
        );
        // A CMap built on another, by its dictionary.
        let cmap = "<< /UseCMap /UniJIS-UCS2-H /Length 71 >>\nstream\nbegincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange endcmap\nendstream";
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding 4 0 R /DescendantFonts [<< /DW 500 >>] >>",
            &[cmap],
            |m| assert_eq!(m.code(&[0, 1]), None),
        );
    }

    #[test]
    fn leaves_overlapping_widths_unknown() {
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /DW 1000 /W [5 [700] 0 10 500] >>] >>",
            &[],
            |m| assert_eq!(m.code(&[0, 5]), None),
        );
    }

    #[test]
    fn leaves_composite_widths_with_a_missing_object_unknown() {
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /W [1 [500 500] 9 0 R [250 250]] >>] >>",
            &[],
            |m| assert_eq!(m.code(&[0, 1]), None),
        );
    }

    #[test]
    fn reads_the_writing_mode_a_cmap_sets() {
        let cmap = |body: &str| format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len());
        let font =
            "<< /Type /Font /Subtype /Type0 /Encoding 4 0 R /DescendantFonts [<< /DW 500 >>] >>";
        let down = cmap(
            "/WMode 1 def begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange endcmap",
        );
        with_font(font, &[&down], |m| assert_eq!(m.writing, Writing::Down));
        let based = cmap("/Base usecmap begincmap endcmap");
        with_font(font, &[&based], |m| assert_eq!(m.writing, Writing::Unknown));
        let across =
            cmap("begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange endcmap");
        with_font(font, &[&across], |m| assert_eq!(m.writing, Writing::Across));
        let notdef = cmap(
            "begincmap 1 begincodespacerange <00> <FF> endcodespacerange 1 begincidrange <20> <7E> 1 endcidrange 1 beginnotdefrange <00> <1F> 1 endnotdefrange endcmap",
        );
        with_font(font, &[&notdef], |m| assert_eq!(m.code(b"A"), None));
        let named =
            "<< /Type /Font /Subtype /Type0 /Encoding /V /DescendantFonts [<< /DW 500 >>] >>";
        with_font(named, &[], |m| assert_eq!(m.writing, Writing::Down));
    }

    #[test]
    fn leaves_type3_fonts_whose_glyph_space_moves_unknown() {
        with_font(
            "<< /Type /Font /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 0.8] /FirstChar 65 /Widths [500] >>",
            &[],
            |m| assert_eq!(m.code(b"A"), None),
        );
    }

    #[test]
    fn reads_identity_and_type3_and_leaves_vertical_unknown() {
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /W [3 5 700] >>] >>",
            &[],
            |m| assert_eq!(m.code(&[0, 4]).unwrap().width, 0.7),
        );
        with_font(
            "<< /Type /Font /Subtype /Type0 /Encoding /Identity-V /DescendantFonts [<< >>] >>",
            &[],
            |m| assert_eq!(m.code(&[0, 4]), None),
        );
        with_font(
            "<< /Type /Font /Subtype /Type3 /FontMatrix [0.01 0 0 0.01 0 0] /FontBBox [0 -20 100 80] /FirstChar 65 /Widths [50] >>",
            &[],
            |m| {
                assert_eq!(m.code(b"A").unwrap().width, 0.5);
                assert!((m.ascent - 0.8).abs() < 1e-6 && (m.descent + 0.2).abs() < 1e-6);
            },
        );
    }
}
