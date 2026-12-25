//! Reading TrueType fonts: WOFF 1.0 or plain sfnt, the tables layout needs
//! (`cmap`, `hmtx`, `hhea`, `head`, `OS/2`, `post`) and the outlines for
//! subsetting (`glyf`, `loca`).

/// Largest table accepted when inflating WOFF (the bundled fonts' tables are far smaller).
const MAX_TABLE: usize = 16 << 20;

pub(crate) fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn i16_at(data: &[u8], offset: usize) -> Option<i16> {
    u16_at(data, offset).map(|v| v as i16)
}

pub(crate) fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

/// A parsed TrueType font with the values layout and PDF embedding need.
#[derive(Debug, Clone)]
pub struct Font {
    tables: Vec<([u8; 4], Vec<u8>)>,
    /// The Unicode `cmap` subtable (format 4 or 12), looked up per character.
    cmap: Vec<u8>,
    pub(crate) advances: Vec<u16>,
    /// Font units per em.
    pub units_per_em: u16,
    /// `hhea` ascender, descender (negative) and line gap, in font units.
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    /// Capital height in font units (`OS/2`, or the ascender for old tables).
    pub cap_height: i16,
    /// `post` italic angle in degrees, underline position (negative: below
    /// the baseline) and thickness in font units.
    pub italic_angle: f32,
    pub underline_position: i16,
    pub underline_thickness: i16,
    /// Bounding box of all glyphs, in font units: x min, y min, x max, y max.
    pub bbox: [i16; 4],
    /// Number of glyphs.
    pub glyph_count: u16,
}

impl Font {
    /// Read a WOFF 1.0 or TrueType (`glyf` outlines) font.
    pub fn parse(data: &[u8]) -> Option<Font> {
        let tables = if data.get(..4)? == b"wOFF" {
            woff_tables(data)?
        } else {
            sfnt_tables(data)?
        };
        let table = |tag: &[u8; 4]| {
            tables
                .iter()
                .find(|(t, _)| t == tag)
                .map(|(_, d)| d.as_slice())
        };
        let head = table(b"head")?;
        let hhea = table(b"hhea")?;
        let maxp = table(b"maxp")?;
        // Optional: a subset written for embedding has neither.
        let post = table(b"post").unwrap_or(&[]);
        table(b"glyf")?;
        table(b"loca")?;
        let glyph_count = u16_at(maxp, 4)?;
        let metrics = usize::from(u16_at(hhea, 34)?);
        let hmtx = table(b"hmtx")?;
        let advances = (0..metrics.min(usize::from(glyph_count)))
            .map(|g| u16_at(hmtx, g * 4))
            .collect::<Option<Vec<_>>>()?;
        if advances.is_empty() {
            return None;
        }
        let ascender = i16_at(hhea, 4)?;
        let os2 = table(b"OS/2");
        let cap_height = os2
            .filter(|t| u16_at(t, 0).is_some_and(|version| version >= 2))
            .and_then(|t| i16_at(t, 88))
            .unwrap_or(ascender);
        let font = Font {
            cmap: table(b"cmap")
                .and_then(unicode_cmap)
                .unwrap_or_default()
                .to_vec(),
            advances,
            units_per_em: u16_at(head, 18)?.max(16),
            ascender,
            descender: i16_at(hhea, 6)?,
            line_gap: i16_at(hhea, 8)?,
            cap_height,
            italic_angle: u32_at(post, 4).map_or(0.0, |v| v as i32 as f32 / 65536.0),
            underline_position: i16_at(post, 8).unwrap_or(0),
            underline_thickness: i16_at(post, 10).unwrap_or(0),
            bbox: [
                i16_at(head, 36)?,
                i16_at(head, 38)?,
                i16_at(head, 40)?,
                i16_at(head, 42)?,
            ],
            glyph_count,
            tables,
        };
        Some(font)
    }

    /// The font as a plain TrueType file, unwrapped from WOFF.
    pub fn sfnt(&self) -> Vec<u8> {
        let mut tables = self.tables.clone();
        tables.sort_unstable_by_key(|t| t.0); // Tags are unique.
        crate::subset::write_sfnt(&tables)
    }

    /// The PostScript name (`name` table, id 6), in its Windows Unicode or
    /// Mac Roman record.
    pub fn postscript_name(&self) -> Option<String> {
        let name = self.table(b"name")?;
        let count = usize::from(u16_at(name, 2)?);
        let strings = usize::from(u16_at(name, 4)?);
        for i in 0..count {
            let at = 6 + i * 12;
            if u16_at(name, at + 6)? != 6 {
                continue;
            }
            let platform = u16_at(name, at)?;
            let len = usize::from(u16_at(name, at + 8)?);
            let start = strings + usize::from(u16_at(name, at + 10)?);
            let bytes = name.get(start..start + len)?;
            let text: String = match platform {
                3 => char::decode_utf16(bytes.chunks_exact(2).filter_map(|b| u16_at(b, 0)))
                    .filter_map(Result::ok)
                    .collect(),
                1 => bytes.iter().map(|&b| char::from(b)).collect(),
                _ => continue,
            };
            // A PostScript name is printable ASCII without spaces or delimiters.
            let valid = !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_ascii_graphic() && !"[](){}<>/%".contains(c));
            if valid {
                return Some(text);
            }
        }
        None
    }

    pub(crate) fn table(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        self.tables
            .iter()
            .find(|(t, _)| t == tag)
            .map(|(_, d)| d.as_slice())
    }

    /// The glyph for a character, if the font has one.
    pub fn glyph(&self, ch: char) -> Option<u16> {
        lookup(&self.cmap, ch as u32).filter(|&g| g != 0 && g < self.glyph_count)
    }

    /// Advance width of a glyph in font units.
    pub fn advance(&self, glyph: u16) -> u16 {
        // Glyphs past the last hmtx entry share its advance.
        let last = self.advances.len().saturating_sub(1);
        self.advances
            .get(usize::from(glyph).min(last))
            .copied()
            .unwrap_or(0)
    }

    /// Advance width of a glyph in points at `size`.
    pub fn advance_pt(&self, glyph: u16, size: f32) -> f32 {
        f32::from(self.advance(glyph)) * size / f32::from(self.units_per_em)
    }

    /// Font units to points at `size`.
    pub fn scale(&self, units: i16, size: f32) -> f32 {
        f32::from(units) * size / f32::from(self.units_per_em)
    }
}

/// Tables of a plain sfnt (TrueType) file.
fn sfnt_tables(data: &[u8]) -> Option<Vec<([u8; 4], Vec<u8>)>> {
    if u32_at(data, 0)? != 0x0001_0000 && data.get(..4)? != b"true" {
        return None;
    }
    let count = usize::from(u16_at(data, 4)?);
    (0..count)
        .map(|i| {
            let entry = 12 + i * 16;
            let tag: [u8; 4] = data.get(entry..entry + 4)?.try_into().ok()?;
            let offset = u32_at(data, entry + 8)? as usize;
            let length = u32_at(data, entry + 12)? as usize;
            Some((tag, data.get(offset..offset.checked_add(length)?)?.to_vec()))
        })
        .collect()
}

/// Tables of a WOFF 1.0 file, inflated where compressed.
fn woff_tables(data: &[u8]) -> Option<Vec<([u8; 4], Vec<u8>)>> {
    let count = usize::from(u16_at(data, 12)?);
    (0..count)
        .map(|i| {
            let entry = 44 + i * 20;
            let tag: [u8; 4] = data.get(entry..entry + 4)?.try_into().ok()?;
            let offset = u32_at(data, entry + 4)? as usize;
            let stored = u32_at(data, entry + 8)? as usize;
            let length = u32_at(data, entry + 12)? as usize;
            let raw = data.get(offset..offset.checked_add(stored)?)?;
            let table = if stored < length {
                if length > MAX_TABLE {
                    return None;
                }
                let out =
                    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, length).ok()?;
                (out.len() == length).then_some(out)?
            } else {
                raw.to_vec()
            };
            Some((tag, table))
        })
        .collect()
}

/// The best Unicode subtable of a `cmap` table: format 12 (all planes) over
/// format 4 (the Basic Multilingual Plane).
fn unicode_cmap(cmap: &[u8]) -> Option<&[u8]> {
    let count = usize::from(u16_at(cmap, 2)?);
    let mut best: Option<(u8, &[u8])> = None;
    for i in 0..count {
        let record = 4 + i * 8;
        let (platform, encoding) = (u16_at(cmap, record)?, u16_at(cmap, record + 2)?);
        let unicode = platform == 0 || (platform == 3 && (encoding == 1 || encoding == 10));
        let Some(sub) = cmap.get(u32_at(cmap, record + 4)? as usize..) else {
            continue;
        };
        let rank = match u16_at(sub, 0)? {
            12 if unicode => 2,
            4 if unicode => 1,
            _ => continue,
        };
        if best.is_none_or(|(r, _)| rank > r) {
            best = Some((rank, sub));
        }
    }
    best.map(|(_, sub)| sub)
}

/// The glyph for character `c` in a format 4 or 12 subtable: a binary search
/// over its sorted segments or groups.
fn lookup(sub: &[u8], c: u32) -> Option<u16> {
    match u16_at(sub, 0)? {
        12 => {
            let groups = u32_at(sub, 12)? as usize;
            let group = |g: usize| {
                let at = 16 + g * 12;
                Some((u32_at(sub, at)?, u32_at(sub, at + 4)?, u32_at(sub, at + 8)?))
            };
            let (mut lo, mut hi) = (0, groups);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let (start, end, first) = group(mid)?;
                if c < start {
                    hi = mid;
                } else if c > end {
                    lo = mid + 1;
                } else {
                    return u16::try_from(first.checked_add(c - start)?).ok();
                }
            }
            None
        }
        4 if c < 0xFFFF => {
            let segments = usize::from(u16_at(sub, 6)? / 2);
            let end_at = |s: usize| u16_at(sub, 14 + s * 2).map(u32::from);
            // The first segment ending at or after `c`.
            let (mut lo, mut hi) = (0, segments);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if end_at(mid)? < c {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let s = lo;
            let start = u32::from(u16_at(sub, 16 + segments * 2 + s * 2)?);
            if s >= segments || c < start {
                return None;
            }
            let delta = u16_at(sub, 16 + segments * 4 + s * 2)?;
            let range_at = 16 + segments * 6 + s * 2;
            let range = usize::from(u16_at(sub, range_at)?);
            if range == 0 {
                return Some((c as u16).wrapping_add(delta));
            }
            let g = u16_at(sub, range_at + range + (c - start) as usize * 2)?;
            Some(if g == 0 { 0 } else { g.wrapping_add(delta) })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use crate::test_util::font;

    #[test]
    fn reads_metrics_compatible_with_calibri() {
        let carlito = font("carlito-regular");
        assert_eq!(carlito.units_per_em, 2048);
        // Calibri's single line: (1950 + 550) / 2048 of the size.
        assert_eq!(
            (carlito.ascender, carlito.descender, carlito.line_gap),
            (1950, -550, 0)
        );
        // Calibri's advance widths: "a" is 981 units, the space 463.
        assert_eq!(carlito.advance(carlito.glyph('a').unwrap()), 981);
        assert_eq!(carlito.advance(carlito.glyph(' ').unwrap()), 463);
        assert!(carlito.glyph('\u{4E00}').is_none());
    }

    #[test]
    fn format_4_and_12_lookups_agree() {
        let font = font("liberation-sans-regular-ext");
        let f4 = super::unicode_cmap(font.table(b"cmap").unwrap()).unwrap();
        assert_eq!(super::u16_at(f4, 0), Some(4));
        // The same mapping as format 12 groups of consecutive glyphs.
        let mut groups: Vec<(u32, u32, u32)> = Vec::new();
        for c in 0..0xFFFF {
            let Some(g) = super::lookup(f4, c).filter(|&g| g != 0) else {
                continue;
            };
            match groups.last_mut() {
                Some((start, end, first))
                    if *end + 1 == c && *first + (c - *start) == u32::from(g) =>
                {
                    *end = c
                }
                _ => groups.push((c, c, u32::from(g))),
            }
        }
        let mut f12 = vec![0, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        f12.extend_from_slice(&(groups.len() as u32).to_be_bytes());
        for (start, end, first) in &groups {
            for v in [start, end, first] {
                f12.extend_from_slice(&v.to_be_bytes());
            }
        }
        let mut found = 0;
        for c in 0..0x11000 {
            let g4 = super::lookup(f4, c).filter(|&g| g != 0);
            assert_eq!(g4, super::lookup(&f12, c), "U+{c:04X}");
            found += usize::from(g4.is_some());
        }
        assert_eq!(found, 1715, "fontTools counts 1715 characters");
        assert_eq!(font.glyph('Ж'), super::lookup(&f12, 0x416));
    }

    #[test]
    fn rejects_other_data() {
        assert!(super::Font::parse(b"not a font at all").is_none());
        assert!(super::Font::parse(b"wOFF").is_none());
    }
}
