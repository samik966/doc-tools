//! List items: the bullet or number a paragraph starts with, and the
//! lists that runs of items form.

use super::*;
use crate::text::Glyph;

/// A bullet or number at the start of a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Marker {
    pub(super) format: Format,
    pub(super) value: u32,
    /// A letter that is also a Roman numeral: its value as one.
    pub(super) roman: Option<u32>,
    /// Where the marker and the text after it start, from the left edge.
    pub(super) x: f32,
    pub(super) text: f32,
    /// From the marker's end to the text.
    pub(super) gap: f32,
    /// The marker's characters, to take out of the runs.
    pub(super) chars: usize,
    /// One line: it needs a list item next to it to be one.
    pub(super) single: bool,
}

/// A list marker: a bullet, or a number, letter or Roman numeral followed
/// by `.` or `)`, or in parentheses. Gives its format, value and, for a
/// letter that is also a numeral, its value as one.
pub(super) fn parse(token: &str) -> Option<(Format, u32, Option<u32>)> {
    let mut chars = token.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let bullet = match c {
            '•' | '◦' | '▪' | '▫' | '■' | '□' | '●' | '○' | '‣' | '⁃' | '–' | '—' | '-' | '*'
            | '➢' | '➤' | '►' | '✓' | '✔' | '◆' | '❖' => Some(c),
            // Symbol and Wingdings bullets, as their fonts map them.
            '\u{F0B7}' | '\u{F06C}' => Some('•'),
            '\u{F0A7}' | '\u{F06E}' => Some('▪'),
            '\u{F0D8}' => Some('➢'),
            '\u{F0FC}' => Some('✓'),
            '\u{F076}' => Some('❖'),
            'o' | '\u{F06F}' => Some('◦'),
            _ => None,
        };
        if let Some(b) = bullet {
            return Some((Format::Bullet(b), 1, None));
        }
    }
    let (open, rest) = match token.strip_prefix('(') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let (body, punct) = match (rest.strip_suffix(')'), rest.strip_suffix('.')) {
        (Some(body), _) if open => (body, Punct::Parens),
        (Some(body), _) => (body, Punct::Paren),
        (None, Some(body)) if !open => (body, Punct::Dot),
        _ => return None,
    };
    if !body.is_empty() && body.len() <= 3 && body.bytes().all(|b| b.is_ascii_digit()) {
        let value = body.parse().ok()?;
        return Some((Format::Number(Numbering::Decimal, punct), value, None));
    }
    let lower = body.bytes().all(|b| b.is_ascii_lowercase());
    let mut letters = body.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        if c.is_ascii_alphabetic() {
            let kind = if lower {
                Numbering::LowerLetter
            } else {
                Numbering::UpperLetter
            };
            let value = u32::from(c.to_ascii_lowercase()) - u32::from('a') + 1;
            return Some((Format::Number(kind, punct), value, roman(body)));
        }
    }
    let kind = if lower {
        Numbering::LowerRoman
    } else {
        Numbering::UpperRoman
    };
    Some((Format::Number(kind, punct), roman(body)?, None))
}

/// The value of a Roman numeral written the usual way, in one case.
fn roman(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 7 {
        return None;
    }
    let lower = text.bytes().all(|b| b.is_ascii_lowercase());
    let digit = |c: char| match c.to_ascii_lowercase() {
        'i' => Some(1),
        'v' => Some(5),
        'x' => Some(10),
        'l' => Some(50),
        'c' => Some(100),
        'd' => Some(500),
        'm' => Some(1000),
        _ => None,
    };
    let values: Vec<u32> = text.chars().map(digit).collect::<Option<_>>()?;
    let mut total = 0;
    for (i, &v) in values.iter().enumerate() {
        if values.get(i + 1).is_some_and(|&n| n > v) {
            total -= v as i64;
        } else {
            total += v as i64;
        }
    }
    let value = u32::try_from(total).ok().filter(|&v| v > 0)?;
    // Written back the usual way, it reads the same: not "iiii" or "vx".
    let mut back = String::new();
    let mut left = value;
    for (n, s) in [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ] {
        while left >= n {
            back.push_str(s);
            left -= n;
        }
    }
    let same = if lower {
        back == text
    } else {
        back.to_ascii_uppercase() == text
    };
    same.then_some(value)
}

/// A letter format as a Roman one.
fn as_roman(format: Format) -> Format {
    match format {
        Format::Number(Numbering::LowerLetter, p) => Format::Number(Numbering::LowerRoman, p),
        Format::Number(Numbering::UpperLetter, p) => Format::Number(Numbering::UpperRoman, p),
        other => other,
    }
}

/// The first `n` characters taken out of `runs`, with the spaces after.
fn strip(runs: &mut Vec<Run>, mut n: usize) {
    for run in runs.iter_mut() {
        let len = run.text.chars().count();
        let take = n.min(len);
        run.text = run.text.chars().skip(take).collect();
        n -= take;
        if n == 0 {
            let trimmed = run.text.trim_start().len();
            if trimmed > 0 {
                run.text = run.text.split_off(run.text.len() - trimmed);
                break;
            }
            run.text.clear();
        }
    }
    runs.retain(|r| !r.text.is_empty());
}

/// Paragraphs that start with a bullet or number become list items: those
/// of more lines that hang from their text, and those of one line next
/// to another item. Runs of items next to each other form lists, levelled
/// by where their markers stand; a list follows its numbers, and a format
/// or number that doesn't follow starts another.
pub(super) fn lists(blocks: &mut [Block]) -> Vec<List> {
    let marked: Vec<bool> = blocks
        .iter()
        .map(|b| matches!(b, Block::Paragraph(p) if p.marker.is_some()))
        .collect();
    let paragraph = |i: usize| match blocks.get(i) {
        Some(Block::Paragraph(p)) => Some(p),
        _ => None,
    };
    // A one-line item needs an item next to it of its size and weight: a
    // numbered heading over a list isn't one of its items.
    let alike = |a: &Paragraph, j: usize| {
        let bold = |p: &Paragraph| p.runs.iter().all(|r| r.bold);
        marked.get(j).copied().unwrap_or(false)
            && paragraph(j).is_some_and(|b| {
                a.size < 1.15 * b.size && b.size < 1.15 * a.size && bold(a) == bold(b)
            })
    };
    let items: Vec<bool> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| match b {
            Block::Paragraph(
                p @ Paragraph {
                    marker: Some(m), ..
                },
            ) => !m.single || (i > 0 && alike(p, i - 1)) || alike(p, i + 1),
            _ => false,
        })
        .collect();
    let mut lists = Vec::new();
    let mut i = 0;
    while i < blocks.len() {
        let start = i;
        while items.get(i).copied().unwrap_or(false) {
            i += 1;
        }
        if i > start {
            if let Some(run) = blocks.get_mut(start..i) {
                number(run, &mut lists);
            }
        } else {
            i += 1;
        }
    }
    for block in blocks.iter_mut() {
        if let Block::Paragraph(p) = block {
            p.marker = None;
        }
    }
    lists
}

/// Number a run of list items, adding the lists they need.
fn number(run: &mut [Block], lists: &mut Vec<List>) {
    const LEVELS: usize = 9;
    let mut xs: Vec<f32> = run
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => p.marker.as_ref().map(|m| m.text),
            Block::Table(_) => None,
        })
        .collect();
    xs.sort_by(f32::total_cmp);
    let mut levels: Vec<f32> = Vec::new();
    for x in xs {
        if levels.last().is_none_or(|l| x - l > 4.0) {
            levels.push(x);
        }
    }
    // The list being numbered, and the last number at each level.
    let mut current: Option<usize> = None;
    let mut counters = [None::<u32>; LEVELS];
    for block in run.iter_mut() {
        let Block::Paragraph(p) = block else { continue };
        let Some(m) = p.marker.take() else { continue };
        let level = levels
            .iter()
            .filter(|&&l| l <= m.text + 4.0)
            .count()
            .saturating_sub(1)
            .min(LEVELS - 1);
        let options: Vec<(Format, u32)> = std::iter::once((m.format, m.value))
            .chain(m.roman.map(|v| (as_roman(m.format), v)))
            .collect();
        // A list starting at "i" counts in Roman numerals.
        let preferred = options
            .iter()
            .find(|o| o.1 == 1)
            .or(options.first())
            .copied()
            .unwrap_or((m.format, m.value));
        let set = current
            .and_then(|k| lists.get(k))
            .and_then(|list: &List| list.get(level).copied().flatten());
        let fit = match set {
            Some((format, start)) => {
                let expected = counters
                    .get(level)
                    .copied()
                    .flatten()
                    .map_or(start, |c| c + 1);
                options
                    .iter()
                    .find(|o| {
                        o.0 == format && (matches!(format, Format::Bullet(_)) || o.1 == expected)
                    })
                    .copied()
            }
            None => current.map(|_| preferred),
        };
        let (format, value) = match fit {
            Some(chosen) => chosen,
            None => {
                lists.push(Vec::new());
                current = Some(lists.len() - 1);
                counters = [None; LEVELS];
                preferred
            }
        };
        let Some(k) = current else { continue };
        if let Some(list) = lists.get_mut(k) {
            if list.len() <= level {
                list.resize(level + 1, None);
            }
            if let Some(slot) = list.get_mut(level) {
                slot.get_or_insert((format, value));
            }
        }
        for (l, counter) in counters.iter_mut().enumerate().skip(level) {
            *counter = (l == level).then_some(value);
        }
        strip(&mut p.runs, m.chars);
        if p.runs.is_empty() {
            continue;
        }
        p.list = Some((k + 1, level as u8));
        p.indent = m.text;
        p.first_line = m.x - m.text;
    }
}

impl Context<'_> {
    /// The bullet or number a paragraph starts with, apart from its text,
    /// which the lines after the first, if any, line up with.
    pub(super) fn marker(&self, line: &Line, left: f32, rest: &[Line]) -> Option<Marker> {
        // Most lines start with a word: no marker, nothing to collect.
        let mut chars = line.parts.iter().flat_map(|f| self.chars(f));
        let lead = chars.find(|g| g.ch != ' ')?.ch;
        if lead.is_ascii() && !(lead.is_ascii_alphanumeric() || matches!(lead, '(' | '-' | '*')) {
            return None;
        }
        // A marker and the start of the text: the first few characters do.
        let glyphs: Vec<&Glyph> = line
            .parts
            .iter()
            .flat_map(|f| self.chars(f))
            .take(24)
            .collect();
        let start = glyphs.iter().position(|g| g.ch != ' ')?;
        let size = line.size;
        let mut end = start;
        while let Some(g) = glyphs.get(end) {
            let apart = end > start
                && glyphs
                    .get(end - 1)
                    .is_some_and(|p| g.x - (p.x + p.width) > 0.25 * size);
            if g.ch == ' ' || apart || end - start >= 8 {
                break;
            }
            end += 1;
        }
        let marks = glyphs.get(start..end)?;
        // A marker is one character, or ends in `.` or `)`.
        if marks.len() > 1 && !marks.last().is_some_and(|g| matches!(g.ch, '.' | ')')) {
            return None;
        }
        let token: String = marks.iter().map(|g| g.ch).collect();
        let (first, mark_end) = (glyphs.get(start)?, glyphs.get(end.checked_sub(1)?)?);
        let next = glyphs.get(end..)?.iter().find(|g| g.ch != ' ')?;
        if next.x - (mark_end.x + mark_end.width) < 0.2 * size {
            return None;
        }
        if rest.iter().any(|l| (l.x0 - next.x).abs() > 0.5 * size) {
            return None;
        }
        let (format, value, roman) = parse(&token)?;
        Some(Marker {
            format,
            value,
            roman,
            x: first.x - left,
            text: next.x - left,
            gap: next.x - (mark_end.x + mark_end.width),
            chars: token.chars().count(),
            single: rest.is_empty(),
        })
    }
}
