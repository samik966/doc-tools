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

use harfrust::{Buffer, Direction, Language, ShapeOptions, ShaperFont};
use pdf_font::lines::{Glyph, Line, Lines};
use pdf_font::scripts::{cjk, script, SCRIPTS};
use std::collections::BTreeMap;
use std::ops::Range;
use std::str::FromStr;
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
    /// Glyph → the character the font's cmap maps to it, for the characters
    /// stamps can hold: the scripts' blocks, Latin and punctuation.
    owners: BTreeMap<u16, char>,
}

/// The characters whose glyphs [`Face::owners`] records. Not the Arabic and
/// Hebrew presentation forms (a joined form's glyph stands for its letter),
/// nor the Indic letters with nukta that shaping composes from their parts.
fn owned_ranges() -> impl Iterator<Item = (u32, u32)> {
    let latin = [(0x20, 0x24F), (0x2000, 0x206F), (0x25CC, 0x25CC)];
    SCRIPTS
        .iter()
        .flat_map(|(_, blocks)| blocks.iter().copied())
        .filter(|&(start, _)| start < 0xFB00)
        .chain(latin)
}

/// Letters with nukta that Unicode keeps decomposed (composition
/// exclusions): text holds them as letter + nukta.
fn nukta_letter(c: char) -> bool {
    matches!(u32::from(c), 0x958..=0x95F | 0x9DC..=0x9DD | 0x9DF | 0xA33 | 0xA36 | 0xA59..=0xA5B | 0xA5E | 0xB5C..=0xB5D)
}

/// The two-part vowels shaping splits, as their parts: the canonical
/// decompositions in these scripts, and Thai and Lao am.
fn split_vowel(c: char) -> Option<[char; 2]> {
    Some(match c {
        '\u{9CB}' => ['\u{9C7}', '\u{9BE}'],
        '\u{9CC}' => ['\u{9C7}', '\u{9D7}'],
        '\u{B48}' => ['\u{B47}', '\u{B56}'],
        '\u{B4B}' => ['\u{B47}', '\u{B3E}'],
        '\u{B4C}' => ['\u{B47}', '\u{B57}'],
        '\u{BCA}' => ['\u{BC6}', '\u{BBE}'],
        '\u{BCB}' => ['\u{BC7}', '\u{BBE}'],
        '\u{BCC}' => ['\u{BC6}', '\u{BD7}'],
        '\u{C48}' => ['\u{C46}', '\u{C56}'],
        '\u{CC0}' => ['\u{CBF}', '\u{CD5}'],
        '\u{CC7}' => ['\u{CC6}', '\u{CD5}'],
        '\u{CC8}' => ['\u{CC6}', '\u{CD6}'],
        '\u{CCA}' => ['\u{CC6}', '\u{CC2}'],
        '\u{CCB}' => ['\u{CCA}', '\u{CD5}'],
        '\u{D4A}' => ['\u{D46}', '\u{D3E}'],
        '\u{D4B}' => ['\u{D47}', '\u{D3E}'],
        '\u{D4C}' => ['\u{D46}', '\u{D57}'],
        '\u{DDA}' => ['\u{DD9}', '\u{DCA}'],
        '\u{DDC}' => ['\u{DD9}', '\u{DCF}'],
        '\u{DDD}' => ['\u{DDC}', '\u{DCA}'],
        '\u{DDE}' => ['\u{DD9}', '\u{DDF}'],
        '\u{E33}' => ['\u{E4D}', '\u{E32}'],
        '\u{EB3}' => ['\u{ECD}', '\u{EB2}'],
        _ => return None,
    })
}

/// `text` with its two-part vowels split, fully.
fn split_vowels(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut stack: Vec<char> = text.chars().rev().collect();
    while let Some(c) = stack.pop() {
        match split_vowel(c) {
            Some([a, b]) => stack.extend([b, a]),
            None => out.push(c),
        }
    }
    out
}

/// Shape each of `texts` as one line with `fonts` (WOFF 1.0 or TrueType
/// files), tried in order for each character. Returns the lines, their
/// glyphs indexing only the fonts used, and those fonts' indices in `fonts`.
///
/// `language` (a BCP 47 tag, such as the browser's) picks the regional
/// forms of Chinese characters, through the CJK font's `locl` feature: a
/// line with kana is shaped as Japanese and one with Hangul as Korean
/// whatever it says.
pub fn shape(
    fonts: &[&[u8]],
    texts: &[&str],
    language: Option<&str>,
) -> Result<(Lines, Vec<usize>), Error> {
    let hint = language.and_then(|tag| Language::from_str(tag).ok());
    if fonts.len() > usize::from(u8::MAX) {
        return Err(Error::BadFont);
    }
    let faces = fonts
        .iter()
        .map(|data| {
            let outline = pdf_font::Font::parse(data).ok_or(Error::BadFont)?;
            let shaping = harfrust::Font::new(outline.sfnt(), 0).ok_or(Error::BadFont)?;
            let mut owners = BTreeMap::new();
            for c in owned_ranges()
                .flat_map(|(start, end)| start..=end)
                .filter_map(char::from_u32)
                .filter(|&c| !nukta_letter(c))
            {
                if let Some(glyph) = outline.glyph(c) {
                    owners.entry(glyph).or_insert(c);
                }
            }
            Ok(Face {
                outline,
                shaping,
                owners,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let shapers: Vec<ShaperFont<'_, '_>> =
        faces.iter().map(|f| ShaperFont::new(&f.shaping)).collect();
    let mut out = Lines::default();
    // Font and glyph → the text it stands for: the first found is kept.
    let mut known = BTreeMap::new();
    for text in texts {
        let language = cjk_language(text).or_else(|| hint.clone());
        let line = shape_line(&faces, &shapers, text, language.as_ref(), &mut known)?;
        out.lines.push(line);
    }
    out.text = known
        .into_iter()
        .map(|((font, glyph), text)| (font, glyph, text))
        .collect();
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

/// The language a line's own characters show: kana is Japanese, Hangul
/// Korean. Not the katakana middle dot, which Chinese text uses too.
fn cjk_language(text: &str) -> Option<Language> {
    let tag = text.chars().find_map(|c| match u32::from(c) {
        0x3040..=0x30FA | 0x30FC..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Some("ja"),
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Some("ko"),
        _ => None,
    })?;
    Language::from_str(tag).ok()
}

fn shape_line(
    faces: &[Face],
    shapers: &[ShaperFont<'_, '_>],
    text: &str,
    language: Option<&Language>,
    known: &mut BTreeMap<(u8, u16), String>,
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
                // Only CJK text: elsewhere a browser's language could
                // switch another script's forms the text didn't ask for.
                let language = language.filter(|_| piece.chars().any(cjk));
                place(
                    face, shaper, font as u8, piece, rtl, language, &mut line, known,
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
    language: Option<&Language>,
    line: &mut Line,
    known: &mut BTreeMap<(u8, u16), String>,
) -> Result<(), Error> {
    let mut buffer = Buffer::new();
    buffer.push_str(piece);
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    buffer.set_language(language.cloned());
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
        let texts = cluster_text(
            &face.owners,
            |g| known.get(&(font, g)).map(String::as_str),
            &glyphs,
            text,
        );
        // The first text a glyph stands for is kept; a glyph standing for
        // none here may stand for its character elsewhere.
        for (id, text) in glyphs.iter().zip(texts) {
            if !text.is_empty() {
                known.entry((font, *id)).or_insert(text);
            }
        }
        for (k, &id) in glyphs.iter().enumerate() {
            let Some(pos) = positions.get(i + k) else {
                continue;
            };
            // Joiners and direction marks come out as the space glyph with
            // no advance: nothing to see, and drawn they'd copy as spaces.
            let hidden = pos.x_advance == 0
                && face
                    .owners
                    .get(&id)
                    .is_some_and(|c| c.is_whitespace() && !text.contains(*c));
            if hidden {
                continue;
            }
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

/// The text each of a cluster's glyphs stands for. A glyph that the font's
/// cmap gives to a character stands for that character wherever it's drawn
/// for it, and for nothing where it's drawn for another (the space glyph
/// for a joiner); a glyph named in an earlier cluster keeps that text. Two-part
/// vowels count as their parts, as shaping splits them: Bengali ো, drawn as
/// ে and া, reads as those two, its canonical decomposition. The cluster's
/// characters no such glyph stands for (conjuncts, ligatures, positional
/// forms) go, in order, to the one glyph neither owned nor named; with none
/// or several, `ActualText` alone carries them.
fn cluster_text<'a>(
    owners: &BTreeMap<u16, char>,
    known: impl Fn(u16) -> Option<&'a str>,
    glyphs: &[u16],
    text: &str,
) -> Vec<String> {
    // The cluster's characters, less one for each glyph that stands for one.
    let mut pool: Vec<char> = split_vowels(text).chars().collect();
    let take = |pool: &mut Vec<char>, c: char| {
        if let Some(i) = pool.iter().position(|&p| p == c) {
            pool.remove(i);
        }
    };
    let mut out = vec![String::new(); glyphs.len()];
    let mut sure = true;
    for (slot, &g) in out.iter_mut().zip(glyphs) {
        if let Some(&c) = owners.get(&g) {
            // In right-to-left runs a bracket is drawn as its mirror: the
            // glyph reads as the shape it shows. A character's glyph drawn
            // for another (Khmer's split vowels) stands for nothing here.
            let drawn = [Some(c), mirror(c)]
                .into_iter()
                .flatten()
                .find(|m| pool.contains(m));
            if let Some(m) = drawn {
                take(&mut pool, m);
                slot.push(c);
            }
        } else if let Some(t) = known(g) {
            // A ligature already named elsewhere keeps that text.
            if t.chars().all(|c| pool.contains(&c)) {
                t.chars().for_each(|c| take(&mut pool, c));
            } else {
                // It draws something else here: what's left is unclear.
                sure = false;
            }
        }
    }
    // The rest goes to the one glyph left to draw it. With several, which
    // draws what is unknown, and a guess would stick for every later use
    // of the glyph: they stay unnamed, and `ActualText` carries the text.
    let mut free = glyphs
        .iter()
        .enumerate()
        .filter(|&(_, &g)| !owners.contains_key(&g) && known(g).is_none());
    if let (true, Some((k, _)), None) = (sure, free.next(), free.next()) {
        if let Some(slot) = out.get_mut(k) {
            *slot = pool.into_iter().collect();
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
    let mut last = None;
    for (at, c) in text.char_indices() {
        let previous = last.replace((at, c));
        if is_letter(c) {
            // A trailing jamo after a precomposed syllable joins it: in
            // another font, it would be drawn apart, so the syllable's font
            // must have it. NFC text never has one there.
            let syllable = previous
                .filter(|&(_, p)| trailing_jamo(c) && ('\u{AC00}'..='\u{D7A3}').contains(&p))
                .and_then(|(p, _)| fonts.get(p).copied());
            let font = match syllable {
                Some(base) => has(base, c).then_some(base),
                None => first(c),
            }
            .ok_or(Error::MissingGlyph(c))?;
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
        let earlier = chars.get(..i).unwrap_or_default();
        let before = earlier
            .iter()
            .rev()
            .find(|&&(_, c)| is_letter(c))
            .and_then(|&(a, _)| fonts.get(a).copied());
        let after = chars
            .get(i + 1..)
            .unwrap_or_default()
            .iter()
            .find(|&&(_, c)| is_letter(c))
            .and_then(|&(a, _)| fonts.get(a).copied());
        // A combining mark goes with the character before it, in that
        // character's font: on its own, it would be shaped with no base.
        let base = earlier.last().and_then(|&(a, _)| fonts.get(a).copied());
        if let (true, Some(base)) = (combining(c), base) {
            if !has(base, c) {
                return Err(Error::MissingGlyph(c));
            }
            if let Some(slot) = fonts.get_mut(at) {
                *slot = base;
            }
            continue;
        }
        let font = [before, after]
            .into_iter()
            .flatten()
            .find(|&f| has(f, c))
            // Format characters (soft hyphens, joiners, direction marks)
            // shape as nothing: in another font, they'd split the word.
            .or_else(|| ignorable(c).then(|| before.or(after).unwrap_or(0)))
            .or_else(|| first(c))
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

/// The bracket or quote a right-to-left run draws in a character's place
/// (Unicode `Bidi_Mirroring_Glyph`, for the pairs stamps are likely to hold).
fn mirror(c: char) -> Option<char> {
    const PAIRS: [(char, char); 8] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('«', '»'),
        ('‹', '›'),
        ('⁅', '⁆'),
        ('⁽', '⁾'),
    ];
    PAIRS.iter().find_map(|&(a, b)| match c {
        _ if c == a => Some(b),
        _ if c == b => Some(a),
        _ => None,
    })
}

/// Combining marks outside the scripts' own blocks: accents, mostly, and the
/// ideographic and Hangul tone marks, which every CJK slice carries.
fn combining(c: char) -> bool {
    pdf_font::scripts::shared_mark(c)
        || matches!(u32::from(c), 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0x302A..=0x302F | 0xFE20..=0xFE2F)
}

/// Hangul trailing consonants, which join the syllable before them.
fn trailing_jamo(c: char) -> bool {
    matches!(u32::from(c), 0x11A8..=0x11FF | 0xD7CB..=0xD7FB)
}

/// Default-ignorable format characters a font needn't have. Variation
/// selectors among them stay with their base, whose font may have the
/// variant (the CJK slices keep their ideographic variation sequences).
fn ignorable(c: char) -> bool {
    matches!(u32::from(c), 0x00AD | 0x034F | 0x061C | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF | 0xE0100..=0xE01EF)
}

#[cfg(test)]
mod tests;
