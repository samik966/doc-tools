//! TrueType subsetting for embedding: keeps the outlines of the glyphs a
//! document uses, and of the components they're built from. Either the rest
//! are emptied and glyph ids stay the same, or the kept glyphs are renumbered
//! from 1 in id order, which drops the other glyphs' `loca` and `hmtx` rows.
//! Either way the PDF maps character codes to glyph ids as `/Identity`.

use crate::sfnt::{u16_at, u32_at};
use crate::Font;
use std::collections::BTreeSet;

/// A font program subset for embedding, and the glyph ids it uses.
#[derive(Debug, Clone)]
pub struct Subset {
    /// A TrueType file.
    pub program: Vec<u8>,
    /// The original ids of the glyphs kept, sorted.
    kept: Vec<u16>,
    /// Kept glyphs are numbered by their place in `kept`.
    renumbered: bool,
}

impl Subset {
    /// A glyph's id in the subset, if it was kept.
    pub fn id(&self, glyph: u16) -> Option<u16> {
        let place = self.kept.binary_search(&glyph).ok()?;
        Some(if self.renumbered { place as u16 } else { glyph })
    }

    /// Original and subset ids of the glyphs kept, by original id.
    pub fn ids(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.kept
            .iter()
            .zip(0..)
            .map(|(&old, place)| (old, if self.renumbered { place } else { old }))
    }
}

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

    /// Left side bearing of a glyph in font units.
    fn bearing(&self, glyph: u16) -> Option<[u8; 2]> {
        let hmtx = self.table(b"hmtx")?;
        let metrics = self.advances.len();
        let g = usize::from(glyph);
        let at = if g < metrics {
            g * 4 + 2
        } else {
            metrics * 4 + (g - metrics) * 2
        };
        Some(u16_at(hmtx, at).unwrap_or(0).to_be_bytes())
    }

    /// A TrueType font with only `glyphs` (plus `.notdef` and composite
    /// components) drawn, and the tables a PDF reader needs to draw them.
    /// Glyph ids stay the same.
    pub fn subset(&self, glyphs: impl IntoIterator<Item = u16>) -> Option<Subset> {
        self.cut(glyphs, false)
    }

    /// As [`Font::subset`], with the kept glyphs renumbered from 1 in id order.
    pub fn subset_renumbered(&self, glyphs: impl IntoIterator<Item = u16>) -> Option<Subset> {
        self.cut(glyphs, true)
    }

    fn cut(&self, glyphs: impl IntoIterator<Item = u16>, renumber: bool) -> Option<Subset> {
        let glyf = self.table(b"glyf")?;
        let mut keep = BTreeSet::from([0]);
        for g in glyphs.into_iter().filter(|&g| g < self.glyph_count) {
            keep.insert(g);
        }
        let mut pending: Vec<u16> = keep.iter().copied().collect();
        while let Some(glyph) = pending.pop() {
            let (start, end) = self.outline(glyph)?;
            let data = glyf.get(start..end)?;
            for at in components(data)? {
                let component = u16_at(data, at)?;
                if component < self.glyph_count && keep.insert(component) {
                    pending.push(component);
                }
            }
        }
        let kept: Vec<u16> = keep.iter().copied().collect();
        let new_id = |old: u16| kept.binary_search(&old).map_or(0, |place| place as u16);
        // The subset's glyphs in its own id order, each with its source.
        let order: Vec<Option<u16>> = if renumber {
            keep.iter().map(|&g| Some(g)).collect()
        } else {
            (0..self.glyph_count)
                .map(|g| keep.contains(&g).then_some(g))
                .collect()
        };
        let count = u16::try_from(order.len()).ok()?;

        let mut new_glyf = Vec::new();
        let mut new_loca = Vec::with_capacity((order.len() + 1) * 4);
        for &source in &order {
            new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
            if let Some(glyph) = source {
                let (start, end) = self.outline(glyph)?;
                let at = new_glyf.len();
                new_glyf.extend_from_slice(glyf.get(start..end)?);
                if renumber {
                    let outline = new_glyf.get_mut(at..)?;
                    for field in components(outline)? {
                        let old = u16_at(outline, field)?;
                        let new = new_id(old);
                        outline
                            .get_mut(field..field + 2)?
                            .copy_from_slice(&new.to_be_bytes());
                    }
                }
                new_glyf.resize(new_glyf.len().next_multiple_of(4), 0);
            }
        }
        new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());

        let mut head = self.table(b"head")?.to_vec();
        head.get_mut(8..12)?.fill(0); // checksum adjustment, recomputed below
        head.get_mut(50..52)?.copy_from_slice(&1u16.to_be_bytes()); // long loca
        let mut tables: Vec<([u8; 4], Vec<u8>)> =
            vec![(*b"glyf", new_glyf), (*b"head", head), (*b"loca", new_loca)];
        if renumber {
            // One full metric per glyph.
            let mut hhea = self.table(b"hhea")?.to_vec();
            hhea.get_mut(34..36)?.copy_from_slice(&count.to_be_bytes());
            let mut maxp = self.table(b"maxp")?.to_vec();
            maxp.get_mut(4..6)?.copy_from_slice(&count.to_be_bytes());
            let mut hmtx = Vec::with_capacity(order.len() * 4);
            for &glyph in keep.iter() {
                hmtx.extend_from_slice(&self.advance(glyph).to_be_bytes());
                hmtx.extend_from_slice(&self.bearing(glyph)?);
            }
            tables.extend([(*b"hhea", hhea), (*b"hmtx", hmtx), (*b"maxp", maxp)]);
        }
        let copied: &[&[u8; 4]] = if renumber {
            &[b"cvt ", b"fpgm", b"prep"]
        } else {
            &[b"cvt ", b"fpgm", b"hhea", b"hmtx", b"maxp", b"prep"]
        };
        for &tag in copied {
            if let Some(data) = self.table(tag) {
                tables.push((*tag, data.to_vec()));
            }
        }
        tables.sort_unstable_by_key(|t| t.0); // Tags are unique.
        Some(Subset {
            program: write_sfnt(&tables),
            kept,
            renumbered: renumber,
        })
    }
}

/// Offsets of the component glyph ids in a composite glyph's outline; none
/// for a simple glyph.
fn components(data: &[u8]) -> Option<Vec<usize>> {
    if data.len() < 10 || u16_at(data, 0)? as i16 >= 0 {
        return Some(Vec::new());
    }
    let mut found = Vec::new();
    let mut at = 10;
    loop {
        let flags = u16_at(data, at)?;
        u16_at(data, at + 2)?;
        found.push(at + 2);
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
pub(crate) fn write_sfnt(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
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
    use crate::test_util::font;

    #[test]
    fn keeps_used_outlines_and_glyph_ids() {
        let carlito = font("carlito-regular");
        let used: BTreeSet<u16> = "Hello".chars().filter_map(|c| carlito.glyph(c)).collect();
        let kept = carlito.subset(used.iter().copied()).unwrap();
        let subset = Font::parse(&kept.program).unwrap();
        assert_eq!(subset.glyph_count, carlito.glyph_count);
        let (old, new) = (
            carlito.table(b"glyf").unwrap(),
            subset.table(b"glyf").unwrap(),
        );
        for &g in &used {
            assert_eq!(kept.id(g), Some(g));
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
    fn renumbers_kept_glyphs_with_their_metrics() {
        let font = font("liberation-sans-regular-ext");
        let used: BTreeSet<u16> = "Стр 0123".chars().filter_map(|c| font.glyph(c)).collect();
        let kept = font.subset_renumbered(used.iter().copied()).unwrap();
        let subset = Font::parse(&kept.program).unwrap();
        // .notdef, the 8 distinct characters and their components, renumbered.
        let count = kept.ids().count();
        assert!(count >= 9);
        assert_eq!(usize::from(subset.glyph_count), count);
        assert!(kept.ids().map(|(_, n)| usize::from(n)).eq(0..count));
        assert!(kept.program.len() < 4000, "{} bytes", kept.program.len());
        let (old, new) = (font.table(b"glyf").unwrap(), subset.table(b"glyf").unwrap());
        for (g, n) in kept.ids() {
            assert_eq!(subset.advance(n), font.advance(g));
            assert_eq!(subset.bearing(n), font.bearing(g));
            let (s, e) = font.outline(g).unwrap();
            let (ns, _) = subset.outline(n).unwrap();
            // Simple outlines are copied; composites point to the new ids.
            if components(&old[s..e]).unwrap().is_empty() {
                assert_eq!(&new[ns..ns + (e - s)], &old[s..e]);
            }
        }
        assert_eq!(checksum(&kept.program), 0xB1B0_AFBA);
    }

    #[test]
    fn keeps_the_components_of_composite_glyphs() {
        let carlito = font("carlito-regular");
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
        for renumber in [false, true] {
            let kept = if renumber {
                carlito.subset_renumbered([composite])
            } else {
                carlito.subset([composite])
            }
            .unwrap();
            let subset = Font::parse(&kept.program).unwrap();
            let glyf = subset.table(b"glyf").unwrap();
            let (s, e) = subset.outline(kept.id(composite).unwrap()).unwrap();
            let parts = components(&glyf[s..e]).unwrap();
            assert!(!parts.is_empty());
            for at in parts {
                let part = u16_at(&glyf[s..e], at).unwrap();
                assert!(part != 0 && part < subset.glyph_count);
                let (ps, pe) = subset.outline(part).unwrap();
                assert!(pe > ps, "component {part} was dropped");
            }
            if renumber {
                assert_eq!(usize::from(subset.glyph_count), kept.ids().count());
            }
        }
    }

    #[test]
    fn writes_a_valid_head_checksum() {
        let carlito = font("carlito-bold");
        let out = carlito.subset([5, 6]).unwrap();
        assert_eq!(checksum(&out.program), 0xB1B0_AFBA);
    }
}
