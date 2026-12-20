//! TrueType subsetting for embedding: keeps the outlines of the glyphs a
//! document uses, and of the components they're built from, and empties the
//! rest. Glyph ids stay the same, so the PDF maps them as `/Identity`.

use super::sfnt::{u16_at, u32_at};
use super::Font;
use std::collections::BTreeSet;

// Composite glyph flags (OpenType `glyf`).
const ARG_WORDS: u16 = 0x0001;
const HAS_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const HAS_XY_SCALE: u16 = 0x0040;
const HAS_2X2: u16 = 0x0080;

impl Font {
    /// Byte range of a glyph's outline in `glyf`.
    fn outline(&self, glyph: u16) -> Option<(usize, usize)> {
        let long = u16_at(self.table(b"head")?, 50)? == 1;
        let loca = self.table(b"loca")?;
        let g = usize::from(glyph);
        let (start, end) = if long {
            (
                u32_at(loca, g * 4)? as usize,
                u32_at(loca, g * 4 + 4)? as usize,
            )
        } else {
            (
                usize::from(u16_at(loca, g * 2)?) * 2,
                usize::from(u16_at(loca, g * 2 + 2)?) * 2,
            )
        };
        (start <= end).then_some((start, end))
    }

    /// A TrueType font with only `glyphs` (plus `.notdef` and composite
    /// components) drawn, and the tables a PDF reader needs to draw them.
    pub fn subset(&self, glyphs: &BTreeSet<u16>) -> Option<Vec<u8>> {
        let glyf = self.table(b"glyf")?;
        let mut keep: BTreeSet<u16> = glyphs
            .iter()
            .copied()
            .filter(|&g| g < self.glyph_count)
            .collect();
        keep.insert(0);
        let mut pending: Vec<u16> = keep.iter().copied().collect();
        while let Some(glyph) = pending.pop() {
            let (start, end) = self.outline(glyph)?;
            let data = glyf.get(start..end)?;
            for component in components(data)? {
                if component < self.glyph_count && keep.insert(component) {
                    pending.push(component);
                }
            }
        }

        let mut new_glyf = Vec::new();
        let mut new_loca = Vec::with_capacity((usize::from(self.glyph_count) + 1) * 4);
        for glyph in 0..self.glyph_count {
            new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
            if keep.contains(&glyph) {
                let (start, end) = self.outline(glyph)?;
                new_glyf.extend_from_slice(glyf.get(start..end)?);
                new_glyf.resize(new_glyf.len().next_multiple_of(4), 0);
            }
        }
        new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());

        let mut head = self.table(b"head")?.to_vec();
        head.get_mut(8..12)?.fill(0); // checksum adjustment, recomputed below
        head.get_mut(50..52)?.copy_from_slice(&1u16.to_be_bytes()); // long loca
        let mut tables: Vec<([u8; 4], Vec<u8>)> =
            vec![(*b"glyf", new_glyf), (*b"head", head), (*b"loca", new_loca)];
        for tag in [b"cvt ", b"fpgm", b"hhea", b"hmtx", b"maxp", b"prep"] {
            if let Some(data) = self.table(tag) {
                tables.push((*tag, data.to_vec()));
            }
        }
        tables.sort_by_key(|t| t.0);
        Some(write_sfnt(&tables))
    }
}

/// Glyph ids a composite glyph is built from; none for a simple glyph.
fn components(data: &[u8]) -> Option<Vec<u16>> {
    if data.len() < 10 || u16_at(data, 0)? as i16 >= 0 {
        return Some(Vec::new());
    }
    let mut found = Vec::new();
    let mut at = 10;
    loop {
        let flags = u16_at(data, at)?;
        found.push(u16_at(data, at + 2)?);
        at += 4 + if flags & ARG_WORDS != 0 { 4 } else { 2 };
        at += if flags & HAS_SCALE != 0 {
            2
        } else if flags & HAS_XY_SCALE != 0 {
            4
        } else if flags & HAS_2X2 != 0 {
            8
        } else {
            0
        };
        if flags & MORE_COMPONENTS == 0 {
            return Some(found);
        }
    }
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0; 4];
        if let Some(w) = word.get_mut(..chunk.len()) {
            w.copy_from_slice(chunk);
        }
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// An sfnt file from tables sorted by tag, with checksums.
fn write_sfnt(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = tables.len() as u16;
    let power = 1u16 << (15 - count.max(1).leading_zeros());
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for value in [
        count,
        power * 16,
        power.trailing_zeros() as u16,
        count * 16 - power * 16,
    ] {
        out.extend_from_slice(&value.to_be_bytes());
    }
    let mut offset = 12 + tables.len() * 16;
    for (tag, data) in tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    let mut head_at = None;
    for (tag, data) in tables {
        if tag == b"head" {
            head_at = Some(out.len());
        }
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    if let Some(at) = head_at {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        if let Some(field) = out.get_mut(at + 8..at + 12) {
            field.copy_from_slice(&adjustment.to_be_bytes());
        }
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
    use crate::font::{FaceId, Family};
    use crate::test_util::font;

    #[test]
    fn keeps_used_outlines_and_glyph_ids() {
        let carlito = font(
            FaceId {
                family: Family::Carlito,
                bold: false,
                italic: false,
            },
            false,
        );
        let used: BTreeSet<u16> = "Hello".chars().filter_map(|c| carlito.glyph(c)).collect();
        let subset = Font::parse(&carlito.subset(&used).unwrap()).unwrap();
        assert_eq!(subset.glyph_count, carlito.glyph_count);
        let (old, new) = (
            carlito.table(b"glyf").unwrap(),
            subset.table(b"glyf").unwrap(),
        );
        for &g in &used {
            let (s, e) = carlito.outline(g).unwrap();
            let (ns, ne) = subset.outline(g).unwrap();
            // Outlines are padded to 4 bytes.
            assert_eq!(&new[ns..ns + (e - s)], &old[s..e]);
            assert!(ne - ns < e - s + 4);
        }
        let unused = carlito.glyph('Z').unwrap();
        assert_eq!(subset.outline(unused).map(|(s, e)| e - s), Some(0));
        assert!(subset.table(b"glyf").unwrap().len() < carlito.table(b"glyf").unwrap().len() / 20);
    }

    #[test]
    fn keeps_the_components_of_composite_glyphs() {
        let carlito = font(
            FaceId {
                family: Family::Carlito,
                bold: false,
                italic: false,
            },
            false,
        );
        // Accented letters are usually composites of a base letter and a mark.
        let composite = "ÄÅÉÑǺ"
            .chars()
            .filter_map(|c| carlito.glyph(c))
            .find(|&g| {
                let (s, e) = carlito.outline(g).unwrap();
                !components(&carlito.table(b"glyf").unwrap()[s..e])
                    .unwrap()
                    .is_empty()
            })
            .expect("a composite glyph");
        let subset = Font::parse(&carlito.subset(&BTreeSet::from([composite])).unwrap()).unwrap();
        let (s, e) = subset.outline(composite).unwrap();
        for part in components(&subset.table(b"glyf").unwrap()[s..e]).unwrap() {
            let (s, e) = subset.outline(part).unwrap();
            assert!(e > s, "component {part} was dropped");
        }
    }

    #[test]
    fn writes_a_valid_head_checksum() {
        let carlito = font(
            FaceId {
                family: Family::Carlito,
                bold: true,
                italic: false,
            },
            false,
        );
        let out = carlito.subset(&BTreeSet::from([5, 6])).unwrap();
        assert_eq!(checksum(&out), 0xB1B0_AFBA);
    }
}
