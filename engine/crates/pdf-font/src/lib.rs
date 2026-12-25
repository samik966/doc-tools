//! TrueType fonts for PDF: reading WOFF 1.0 or plain sfnt files, subsetting
//! them to the glyphs used, and writing them as a Type 0 font with a
//! `CIDFontType2` program, glyph ids as character codes (`Identity-H`) and a
//! `ToUnicode` map, so text can be selected and searched.

pub mod lines;
pub mod scripts;
mod sfnt;
mod subset;

pub use sfnt::Font;
pub use subset::Subset;

use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Finish, Name, Pdf, Rect, Ref, Str};
use std::collections::BTreeMap;

/// The objects one embedded font is written as; the Type 0 font is the one
/// pages name in their resources.
#[derive(Debug, Clone, Copy)]
pub struct Refs {
    pub type0: Ref,
    pub cid: Ref,
    pub descriptor: Ref,
    pub file: Ref,
    pub cmap: Ref,
}

impl Refs {
    /// Five new ids from `alloc`.
    pub fn new(mut alloc: impl FnMut() -> Ref) -> Self {
        Self {
            type0: alloc(),
            cid: alloc(),
            descriptor: alloc(),
            file: alloc(),
            cmap: alloc(),
        }
    }
}

/// How a font is described to PDF readers.
#[derive(Debug, Clone, Copy)]
pub struct Style<'a> {
    /// PostScript name, written after the subset tag.
    pub name: &'a str,
    pub flags: FontFlags,
    /// Dominant vertical stem width, in thousandths of an em.
    pub stem_v: f32,
}

/// The text a glyph stands for in `ToUnicode`: a character, or the cluster
/// of characters a shaped glyph was formed from.
pub trait GlyphText {
    fn map(&self, cmap: &mut UnicodeCmap, code: u16);
}

impl GlyphText for char {
    fn map(&self, cmap: &mut UnicodeCmap, code: u16) {
        cmap.pair(code, *self);
    }
}

impl GlyphText for String {
    fn map(&self, cmap: &mut UnicodeCmap, code: u16) {
        let mut chars = self.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => cmap.pair(code, ch),
            (Some(_), Some(_)) => cmap.pair_with_multiple(code, self.chars()),
            _ => {}
        }
    }
}

/// Write `subset`, cut from `font`, with the widths of the glyphs in `text`
/// and the text each stands for. `text` is keyed by `font`'s glyph ids;
/// content streams draw the subset's ([`Subset::id`]).
pub fn write<T: GlyphText>(
    pdf: &mut Pdf,
    refs: Refs,
    font: &Font,
    style: &Style<'_>,
    subset: &Subset,
    text: &BTreeMap<u16, T>,
) {
    let mut unicode = UnicodeCmap::new(
        Name(b"Custom"),
        SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"UCS"),
            supplement: 0,
        },
    );
    // .notdef stands for every missing character: it maps to none of them.
    for (&glyph, text) in text.iter().filter(|(&glyph, _)| glyph != 0) {
        if let Some(id) = subset.id(glyph) {
            text.map(&mut unicode, id);
        }
    }
    let glyphs: Vec<u16> = text.keys().copied().collect();
    write_font(pdf, refs, font, style, subset, &glyphs, &unicode.finish());
}

/// [`write`] past the `ToUnicode` map, which varies by text type: one copy
/// in the binary for both.
fn write_font(
    pdf: &mut Pdf,
    refs: Refs,
    font: &Font,
    style: &Style<'_>,
    subset: &Subset,
    glyphs: &[u16],
    cmap: &[u8],
) {
    let base = format!("{}+{}", subset_tag(style.name, glyphs.iter()), style.name);
    let units = |v: i16| f32::from(v) * 1000.0 / f32::from(font.units_per_em);

    pdf.type0_font(refs.type0)
        .base_font(Name(base.as_bytes()))
        .encoding_predefined(Name(b"Identity-H"))
        .descendant_font(refs.cid)
        .to_unicode(refs.cmap);
    let mut cid_font = pdf.cid_font(refs.cid);
    cid_font
        .subtype(CidFontType::Type2)
        .base_font(Name(base.as_bytes()))
        .system_info(SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        })
        .font_descriptor(refs.descriptor)
        .cid_to_gid_map_predefined(Name(b"Identity"))
        .default_width(units(font.advance(0) as i16));
    let mut widths = cid_font.widths();
    for (glyph, id) in subset.ids() {
        if glyph == 0 || glyphs.binary_search(&glyph).is_ok() {
            widths.consecutive(id, [units(font.advance(glyph) as i16)]);
        }
    }
    widths.finish();
    cid_font.finish();

    let [x0, y0, x1, y1] = font.bbox;
    pdf.font_descriptor(refs.descriptor)
        .name(Name(base.as_bytes()))
        .flags(style.flags)
        .bbox(Rect::new(units(x0), units(y0), units(x1), units(y1)))
        .italic_angle(font.italic_angle)
        .ascent(units(font.ascender))
        .descent(units(font.descender))
        .cap_height(units(font.cap_height))
        .stem_v(style.stem_v)
        .font_file2(refs.file);
    pdf.stream(refs.file, &subset.program)
        .pair(Name(b"Length1"), subset.program.len() as i32);
    pdf.cmap(refs.cmap, cmap);
}

/// Six capital letters naming a subset, as PDF requires: derived from the
/// font's name and its glyphs, so the output is reproducible.
fn subset_tag<'a>(name: &str, glyphs: impl Iterator<Item = &'a u16>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let bytes = name.bytes().chain(glyphs.flat_map(|g| g.to_be_bytes()));
    for byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (0..6)
        .map(|i| char::from(b'A' + ((hash >> (i * 8)) % 26) as u8))
        .collect()
}

#[cfg(test)]
pub(crate) mod test_util {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::Font;
    use std::path::PathBuf;

    /// A bundled font from `web/src/platform/fonts`, by file name without `.woff`.
    pub fn font(name: &str) -> Font {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../web/src/platform/fonts")
            .join(format!("{name}.woff"));
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("font {}: {e}", path.display()));
        Font::parse(&data).expect("bundled font parses")
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn writes_a_font_with_widths_and_text() {
        let font = test_util::font("liberation-sans-regular-ext");
        let text: BTreeMap<u16, char> = ['Ж', 'ő']
            .iter()
            .map(|&c| (font.glyph(c).unwrap(), c))
            .collect();
        let mut pdf = Pdf::new();
        let mut next = 0;
        let refs = Refs::new(|| {
            next += 1;
            Ref::new(next)
        });
        let style = Style {
            name: "DTGrotesk-Regular",
            flags: FontFlags::SYMBOLIC,
            stem_v: 80.0,
        };
        let subset = font.subset_renumbered(text.keys().copied()).unwrap();
        write(&mut pdf, refs, &font, &style, &subset, &text);
        let out = pdf.finish();
        let has = |s: &[u8]| out.windows(s.len()).any(|w| w == s);
        assert!(has(b"/Identity-H"));
        assert!(has(b"+DTGrotesk-Regular"));
        assert!(has(b"/FontFile2"));
        // Text maps back to Unicode from the subset's ids: Ж is U+0416.
        let zhe = subset.id(font.glyph('Ж').unwrap()).unwrap();
        assert!(zhe < 10);
        assert!(has(format!("<{zhe:04X}> <0416>").as_bytes()));
    }
}
