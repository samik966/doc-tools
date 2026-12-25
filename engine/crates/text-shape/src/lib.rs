//! Shaping lines of text for PDF stamps, in scripts whose glyphs depend on
//! their neighbours (Indic conjuncts, Arabic joining, Thai marks) or that run
//! right to left (ADR 0021).
//!
//! Each line is split into runs of one direction by the Unicode
//! Bidirectional Algorithm, each run into pieces of one font (the first in
//! the list that has a character, with digits, spaces and punctuation kept
//! in the font beside them), and each piece is shaped with HarfBuzz's rules
//! (harfrust). The result is [`pdf_font::lines::Lines`]: glyphs in visual
//! order with their positions in ems, and the text each glyph stands for.

use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};
use pdf_font::lines::{Glyph, Line, Lines};
use pdf_font::scripts::script;
use std::collections::BTreeSet;
use std::ops::Range;
use unicode_bidi::BidiInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// No font in the list has this character.
    MissingGlyph(char),
    /// A font file that can't be read, or more than 255 fonts.
    BadFont,
}

struct Face {
    outline: pdf_font::Font,
    shaping: harfrust::Font,
}

/// Shape each of `texts` as one line with `fonts` (WOFF 1.0 or TrueType
/// files), tried in order for each character. Returns the lines, their
/// glyphs indexing only the fonts used, and those fonts' indices in `fonts`.
pub fn shape(fonts: &[&[u8]], texts: &[&str]) -> Result<(Lines, Vec<usize>), Error> {
    if fonts.len() > usize::from(u8::MAX) {
        return Err(Error::BadFont);
    }
    let faces = fonts
        .iter()
        .map(|data| {
            let outline = pdf_font::Font::parse(data).ok_or(Error::BadFont)?;
            let shaping = harfrust::Font::new(outline.sfnt(), 0).ok_or(Error::BadFont)?;
            Ok(Face { outline, shaping })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let shapers: Vec<ShaperFont<'_, '_>> =
        faces.iter().map(|f| ShaperFont::new(&f.shaping)).collect();
    let mut out = Lines::default();
    let mut seen = BTreeSet::new();
    for text in texts {
        let line = shape_line(&faces, &shapers, text, &mut out.text, &mut seen)?;
        out.lines.push(line);
    }
    // Only the fonts drawn from: the others needn't be downloaded or embedded.
    let mut used: Vec<usize> = out
        .lines
        .iter()
        .flat_map(|l| &l.glyphs)
        .map(|g| usize::from(g.font))
        .collect();
    used.sort_unstable();
    used.dedup();
    let index = |font: u8| {
        used.binary_search(&usize::from(font))
            .map_or(0, |i| i as u8)
    };
    for g in out.lines.iter_mut().flat_map(|l| &mut l.glyphs) {
        g.font = index(g.font);
    }
    for entry in &mut out.text {
        entry.0 = index(entry.0);
    }
    Ok((out, used))
}

fn shape_line(
    faces: &[Face],
    shapers: &[ShaperFont<'_, '_>],
    text: &str,
    entries: &mut Vec<(u8, u16, String)>,
    seen: &mut BTreeSet<(u8, u16)>,
) -> Result<Line, Error> {
    let fonts = choose_fonts(faces, text)?;
    let mut line = Line::default();
    let info = BidiInfo::new(text, None);
    for paragraph in &info.paragraphs {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let rtl = levels.get(run.start).is_some_and(|l| l.is_rtl());
            let mut pieces = pieces(&fonts, text, run);
            if rtl {
                pieces.reverse(); // Shaped one by one, laid out right to left.
            }
            for (font, range) in pieces {
                let (Some(face), Some(shaper), Some(piece)) =
                    (faces.get(font), shapers.get(font), text.get(range))
                else {
                    continue;
                };
                place(
                    face, shaper, font as u8, piece, rtl, &mut line, entries, seen,
                )?;
            }
        }
    }
    Ok(line)
}

/// Shape `piece` in one font and append its glyphs to `line`.
/// [`Error::BadFont`] when the font can't shape it.
#[allow(clippy::too_many_arguments)]
fn place(
    face: &Face,
    shaper: &ShaperFont<'_, '_>,
    font: u8,
    piece: &str,
    rtl: bool,
    line: &mut Line,
    entries: &mut Vec<(u8, u16, String)>,
    seen: &mut BTreeSet<(u8, u16)>,
) -> Result<(), Error> {
    let mut buffer = Buffer::new();
    buffer.push_str(piece);
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    harfrust::shape(shaper, &mut buffer, ShapeOptions::new()).map_err(|_| Error::BadFont)?;
    let em = f32::from(face.outline.units_per_em.max(1));
    let infos = buffer.glyph_infos();
    let positions = buffer.glyph_positions();
    // Clusters are byte offsets into `piece`; a cluster's text runs to the
    // next larger one. A cluster's glyphs are adjacent.
    let mut starts: Vec<usize> = infos.iter().map(|g| g.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut i = 0;
    while i < infos.len() {
        let cluster = infos.get(i).map_or(0, |g| g.cluster as usize);
        let n = infos
            .get(i..)
            .unwrap_or_default()
            .iter()
            .take_while(|g| g.cluster as usize == cluster)
            .count();
        let end = starts
            .iter()
            .find(|&&s| s > cluster)
            .copied()
            .unwrap_or(piece.len());
        let text = piece.get(cluster..end).unwrap_or_default();
        let glyphs: Vec<u16> = infos
            .get(i..i + n)
            .unwrap_or_default()
            .iter()
            .map(|g| u16::try_from(g.glyph_id).unwrap_or(0))
            .collect();
        for (id, text) in glyphs
            .iter()
            .zip(cluster_text(&face.outline, &glyphs, text))
        {
            // The first text a glyph stands for is kept; a glyph standing
            // for none here may stand for its character elsewhere.
            if !text.is_empty() && seen.insert((font, *id)) {
                entries.push((font, *id, text));
            }
        }
        for (k, &id) in glyphs.iter().enumerate() {
            let Some(pos) = positions.get(i + k) else {
                continue;
            };
            line.glyphs.push(Glyph {
                font,
                id,
                x: line.width + pos.x_offset as f32 / em,
                y: pos.y_offset as f32 / em,
            });
            line.width += pos.x_advance as f32 / em;
        }
        i += n.max(1);
    }
    Ok(())
}

/// The text each of a cluster's glyphs stands for: a glyph that is a
/// character's own (the font's cmap maps the character to it) stands for
/// that character, so a glyph shared by several clusters maps the same way
/// in each; the characters left (conjuncts, ligatures, reordered marks)
/// go, in order, to the first glyph that has none, or else the first glyph.
fn cluster_text(font: &pdf_font::Font, glyphs: &[u16], text: &str) -> Vec<String> {
    let mut out = vec![String::new(); glyphs.len()];
    let mut left = String::new();
    for c in text.chars() {
        let own = glyphs.iter().position(|&g| font.glyph(c) == Some(g));
        match own {
            Some(k) if out.get(k).is_some_and(String::is_empty) => {
                if let Some(slot) = out.get_mut(k) {
                    slot.push(c);
                }
            }
            _ => left.push(c),
        }
    }
    if !left.is_empty() {
        let k = out.iter().position(String::is_empty).unwrap_or(0);
        if let Some(slot) = out.get_mut(k) {
            slot.insert_str(0, &left);
        }
    }
    out
}

/// Which font draws each character of `text` (per byte offset of a
/// character start; other offsets are unused).
fn choose_fonts(faces: &[Face], text: &str) -> Result<Vec<usize>, Error> {
    let has = |font: usize, c: char| {
        faces
            .get(font)
            .is_some_and(|f| f.outline.glyph(c).is_some())
    };
    let first = |c: char| (0..faces.len()).find(|&f| has(f, c));
    let mut fonts = vec![usize::MAX; text.len()];
    // Letters first: their own script's font, or the first that has them.
    for (at, c) in text.char_indices() {
        if is_letter(c) {
            let font = first(c).ok_or(Error::MissingGlyph(c))?;
            if let Some(slot) = fonts.get_mut(at) {
                *slot = font;
            }
        }
    }
    // Then the rest takes the font of the letter before it, or after it,
    // when that font has it: digits and punctuation match the text beside them.
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        if is_letter(c) {
            continue;
        }
        let before = chars
            .get(..i)
            .unwrap_or_default()
            .iter()
            .rev()
            .filter_map(|&(a, _)| fonts.get(a).copied())
            .find(|&f| f != usize::MAX);
        let after = chars
            .get(i + 1..)
            .unwrap_or_default()
            .iter()
            .find(|&&(_, c)| is_letter(c))
            .and_then(|&(a, _)| fonts.get(a).copied());
        let font = [before, after]
            .into_iter()
            .flatten()
            .find(|&f| has(f, c))
            .or_else(|| first(c))
            // Format characters (joiners, direction marks) shape as nothing.
            .or_else(|| ignorable(c).then(|| before.or(after).unwrap_or(0)))
            .ok_or(Error::MissingGlyph(c))?;
        if let Some(slot) = fonts.get_mut(at) {
            *slot = font;
        }
    }
    Ok(fonts)
}

/// The text's byte ranges in `run` drawn by one font each, in logical order.
fn pieces(fonts: &[usize], text: &str, run: Range<usize>) -> Vec<(usize, Range<usize>)> {
    let mut out: Vec<(usize, Range<usize>)> = Vec::new();
    for (at, c) in text.get(run.clone()).unwrap_or_default().char_indices() {
        let at = run.start + at;
        let font = fonts.get(at).copied().unwrap_or(0);
        let end = at + c.len_utf8();
        match out.last_mut() {
            Some((f, range)) if *f == font => range.end = end,
            _ => out.push((font, at..end)),
        }
    }
    out
}

/// Letters (and their scripts' marks) choose their font; everything else,
/// the Indic dandas included, follows them.
fn is_letter(c: char) -> bool {
    script(c).is_some() || c.is_alphabetic()
}

/// Default-ignorable format characters a font needn't have.
fn ignorable(c: char) -> bool {
    matches!(u32::from(c), 0x00AD | 0x034F | 0x061C | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF)
}

#[cfg(test)]
mod tests;
