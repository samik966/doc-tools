//! What text extraction needs from a PDF font (ISO 32000-1, 9.5 to 9.10):
//! how its strings split into codes, each code's text and width, and a
//! name and style to write in the Word document.

use crate::cmap::{read_code, CMap};
use crate::encoding::{self, Base};
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};

/// A font as text extraction reads it.
#[derive(Debug)]
pub struct Font {
    /// The family to name in the Word document, e.g. `Times New Roman`.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Fixed pitch, as code is set: its lines are kept as they are.
    pub fixed: bool,
    codes: Codes,
    to_unicode: Option<CMap>,
    widths: Widths,
    /// Glyph space to text space: 1/1000, or a Type 3 font's matrix.
    scale: f32,
}

#[derive(Debug)]
enum Codes {
    /// One byte per code, with the character of each from the encoding.
    Simple(Box<[Option<char>; 256]>),
    /// Codes by a CMap's code space ranges; two bytes without one.
    Cid(CMap),
    /// A predefined CMap that isn't read: every byte is an unknown code.
    Unsupported,
}

#[derive(Debug)]
enum Widths {
    /// From the first code on.
    Simple(u32, Vec<f32>, f32),
    /// Code ranges with a width each, sorted, and the default.
    Cid(Vec<(u32, u32, f32)>, f32),
}

/// One code of a string.
pub struct Code {
    /// Its text; empty when the font doesn't say.
    pub text: String,
    /// Advance in text space, before character and word spacing.
    pub width: f32,
    /// A single-byte code 32, which word spacing applies to.
    pub space: bool,
    /// Its length in bytes.
    pub len: usize,
}

/// Fonts whose widths aren't given: average widths by family, in glyph
/// space, for the standard 14 fonts (their AFM averages, rounded).
fn standard_width(name: &str) -> f32 {
    if name.contains("Courier") {
        600.0
    } else if name.contains("Times") {
        480.0
    } else {
        540.0
    }
}

impl Font {
    pub fn read(dict: &Dict) -> Font {
        let subtype = name(dict, b"Subtype");
        let base = name(dict, b"BaseFont");
        let to_unicode = dict
            .get::<Stream>(b"ToUnicode")
            .and_then(|s| s.decoded().ok())
            .map(|data| CMap::parse(&data));
        let (codes, widths, descriptor) = if subtype == "Type0" {
            let descendant: Option<Dict> = dict
                .get::<Array>(b"DescendantFonts")
                .and_then(|a| a.iter::<Dict>().next());
            // An embedded CMap, or a predefined one of two-byte codes:
            // Identity, UCS-2 and UTF-16 (BMP). Others, CJK encodings of
            // mixed code lengths, aren't read: their text comes out as unknown.
            let cmap = match dict.get::<Object>(b"Encoding") {
                Some(Object::Stream(s)) => s.decoded().ok().map(|data| CMap::parse(&data)),
                Some(Object::Name(n))
                    if !["Identity", "UCS2", "UTF16"]
                        .iter()
                        .any(|k| n.as_str().contains(k)) =>
                {
                    None
                }
                _ => Some(CMap::default()),
            };
            let widths = descendant
                .as_ref()
                .map_or(Widths::Cid(Vec::new(), 1000.0), cid_widths);
            let descriptor = descendant.and_then(|d| d.get::<Dict>(b"FontDescriptor"));
            let codes = cmap.map_or(Codes::Unsupported, Codes::Cid);
            (codes, widths, descriptor)
        } else {
            let descriptor = dict.get::<Dict>(b"FontDescriptor");
            let first = dict.get::<u32>(b"FirstChar").unwrap_or(0);
            let list: Vec<f32> = dict
                .get::<Array>(b"Widths")
                .map(|a| a.iter::<f32>().collect())
                .unwrap_or_default();
            // Codes past `Widths` take `MissingWidth`, 0 by default; a font
            // without widths, one of the standard 14, an average.
            let missing = descriptor
                .as_ref()
                .and_then(|d| d.get::<f32>(b"MissingWidth"))
                .unwrap_or_else(|| {
                    if list.is_empty() {
                        standard_width(&base)
                    } else {
                        0.0
                    }
                });
            let symbolic = descriptor
                .as_ref()
                .and_then(|d| d.get::<u32>(b"Flags"))
                .is_some_and(|f| f & 4 != 0 && f & 32 == 0);
            let table = simple_encoding(dict, symbolic);
            (
                Codes::Simple(table),
                Widths::Simple(first, list, missing),
                descriptor,
            )
        };
        let scale = match dict.get::<Array>(b"FontMatrix") {
            Some(m) if subtype == "Type3" => m.iter::<f32>().next().unwrap_or(0.001),
            _ => 0.001,
        };
        let (family, mut bold, mut italic) = style(&base);
        let mut fixed = ["Courier", "Mono", "Consolas", "Code"]
            .iter()
            .any(|n| family.contains(n));
        if let Some(d) = descriptor {
            let flags = d.get::<u32>(b"Flags").unwrap_or(0);
            fixed |= flags & 1 != 0;
            italic |= flags & 64 != 0 || d.get::<f32>(b"ItalicAngle").is_some_and(|a| a != 0.0);
            bold |=
                flags & (1 << 18) != 0 || d.get::<f32>(b"FontWeight").is_some_and(|w| w >= 600.0);
        }
        Font {
            family,
            bold,
            italic,
            fixed,
            codes,
            to_unicode,
            widths,
            scale,
        }
    }

    /// The first code of `bytes`.
    pub fn code(&self, bytes: &[u8]) -> Option<Code> {
        let len = match &self.codes {
            Codes::Simple(_) | Codes::Unsupported => 1,
            Codes::Cid(cmap) => cmap.code_length(bytes, 2),
        };
        if let Codes::Unsupported = self.codes {
            read_code(bytes, 1)?;
            return Some(Code {
                text: String::new(),
                width: 0.0,
                space: false,
                len: 1,
            });
        }
        let code = read_code(bytes, len)?;
        let text = match (
            self.to_unicode.as_ref().and_then(|m| m.lookup(code)),
            &self.codes,
        ) {
            (Some(text), _) => text,
            (None, Codes::Simple(table)) => table
                .get(code as usize)
                .copied()
                .flatten()
                .map(String::from)
                .unwrap_or_default(),
            (None, _) => String::new(),
        };
        let width = match &self.widths {
            Widths::Simple(first, list, missing) => code
                .checked_sub(*first)
                .and_then(|i| list.get(i as usize))
                .copied()
                .unwrap_or(*missing),
            Widths::Cid(ranges, default) => {
                // `W` is indexed by CID.
                let code = match &self.codes {
                    Codes::Cid(cmap) => cmap.cid(code),
                    _ => code,
                };
                let i = ranges.partition_point(|r| r.0 <= code);
                ranges
                    .get(..i)
                    .and_then(|r| r.iter().rev().find(|r| code <= r.1))
                    .map_or(*default, |r| r.2)
            }
        };
        Some(Code {
            text,
            width: width * self.scale,
            space: len == 1 && code == 32,
            len: len as usize,
        })
    }
}

fn name(dict: &Dict, key: &[u8]) -> String {
    dict.get::<Name>(key)
        .map(|n| n.as_str().to_owned())
        .unwrap_or_default()
}

/// Widths of a CIDFont (9.7.4.3): `W` entries as ranges, sorted.
fn cid_widths(font: &Dict) -> Widths {
    let default = font.get::<f32>(b"DW").unwrap_or(1000.0);
    let mut ranges = Vec::new();
    if let Some(w) = font.get::<Array>(b"W") {
        let mut items = w.iter::<Object>().peekable();
        while let Some(Object::Number(first)) = items.next() {
            let first = first.as_i64().max(0) as u32;
            match items.next() {
                Some(Object::Array(list)) => {
                    for (i, width) in list.iter::<f32>().enumerate() {
                        let code = first.saturating_add(i as u32);
                        ranges.push((code, code, width));
                    }
                }
                Some(Object::Number(last)) => {
                    let last = last.as_i64().max(0) as u32;
                    if let Some(Object::Number(width)) = items.next() {
                        ranges.push((first, last.max(first), width.as_f32()));
                    }
                }
                _ => break,
            }
        }
    }
    ranges.sort_by_key(|r| r.0);
    Widths::Cid(ranges, default)
}

/// The character of each code of a simple font: its base encoding with
/// the `Differences` (9.6.6). A symbolic font without an encoding keeps
/// its own, which only `ToUnicode` can tell: Latin-1 is the guess.
fn simple_encoding(dict: &Dict, symbolic: bool) -> Box<[Option<char>; 256]> {
    let encoding = dict.get::<Object>(b"Encoding");
    let base_name = match &encoding {
        Some(Object::Name(n)) => Some(n.as_str().to_owned()),
        Some(Object::Dict(d)) => d
            .get::<Name>(b"BaseEncoding")
            .map(|n| n.as_str().to_owned()),
        _ => None,
    };
    let base = base_name
        .and_then(|n| Base::from_name(n.as_bytes()))
        .unwrap_or(if symbolic {
            Base::WinAnsi
        } else {
            Base::Standard
        });
    let mut table = Box::new([None; 256]);
    for (code, slot) in table.iter_mut().enumerate() {
        *slot = base.char(code as u8);
    }
    if let Some(Object::Dict(d)) = encoding {
        if let Some(differences) = d.get::<Array>(b"Differences") {
            let mut code = 0usize;
            for item in differences.iter::<Object>() {
                match item {
                    Object::Number(n) => code = n.as_i64().clamp(0, 255) as usize,
                    Object::Name(n) => {
                        if let Some(slot) = table.get_mut(code) {
                            *slot = encoding::glyph(n.as_str());
                        }
                        code += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    table
}

/// The family, bold and italic of a `BaseFont` name, e.g.
/// `ABCDEF+TimesNewRomanPS-BoldItalicMT` is Times New Roman, bold, italic.
pub fn style(base: &str) -> (String, bool, bool) {
    // A subset's tag: six capitals and a plus.
    let name = match base.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => base,
    };
    // The family comes before the style, after a hyphen or comma, or run
    // on as in "ArialBold".
    let family = name.split_once(['-', ',']).map_or(name, |s| s.0);
    let family = ["BoldItalic", "BoldOblique", "Bold", "Italic", "Oblique"]
        .iter()
        .find_map(|s| family.strip_suffix(s).filter(|f| !f.is_empty()))
        .unwrap_or(family);
    let lower = name.to_ascii_lowercase();
    let bold = ["bold", "black", "heavy", "semibold", "demi"]
        .iter()
        .any(|s| lower.contains(s));
    let italic = lower.contains("italic") || lower.contains("oblique");
    let family = family
        .trim_end_matches("PSMT")
        .trim_end_matches("MT")
        .trim_end_matches("PS");
    let family = match family {
        "Helvetica" | "ArialMT" => "Arial".to_owned(),
        "Times" | "TimesNewRoman" | "Times New Roman" => "Times New Roman".to_owned(),
        "Courier" | "CourierNew" => "Courier New".to_owned(),
        _ => spaced(family),
    };
    (family, bold, italic)
}

/// `LiberationSerif` as `Liberation Serif`: a space before each capital
/// that follows a small letter.
fn spaced(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut previous = ' ';
    for c in name.chars() {
        if c.is_ascii_uppercase() && previous.is_ascii_lowercase() {
            out.push(' ');
        }
        out.push(c);
        previous = c;
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;

    #[test]
    fn names_families_and_styles() {
        let check = |base, family: &str, bold, italic| {
            assert_eq!(style(base), (family.to_owned(), bold, italic), "{base}");
        };
        check(
            "ABCDEF+TimesNewRomanPS-BoldItalicMT",
            "Times New Roman",
            true,
            true,
        );
        check("ArialMT", "Arial", false, false);
        check("Helvetica-Oblique", "Arial", false, true);
        check("BAAAAA+LiberationSans-Bold", "Liberation Sans", true, false);
        check("Calibri,Bold", "Calibri", true, false);
        check("CourierNewPSMT", "Courier New", false, false);
        check("ArialBold", "Arial", true, false);
        check("GeorgiaBoldItalic", "Georgia", true, true);
    }
}
