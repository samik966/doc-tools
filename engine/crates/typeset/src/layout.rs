//! Line breaking and pagination.
//!
//! Lines are filled greedily, as Word does: a word goes on the line if it
//! fits, otherwise it starts the next one. Knuth–Plass would choose better
//! breaks, but not Word's. Break opportunities follow Unicode line breaking
//! (UAX #14); spaces at the end of a line hang into the margin.

use crate::font::{FaceId, Font};
use crate::model::{
    Align, Baseline, Block, Document, Inline, LineSpacing, PageSetup, Paragraph, ParagraphStyle,
    RunStyle,
};
use std::collections::{BTreeMap, HashMap};
use unicode_linebreak::{linebreaks, BreakOpportunity};

/// Superscript and subscript: Word's size and shift, as fractions of the size.
const SCRIPT_SIZE: f32 = 0.65;
const SUPER_RISE: f32 = 0.33;
const SUB_RISE: f32 = -0.14;

/// The loaded fonts, one file per face.
#[derive(Debug, Default)]
pub struct Fonts(HashMap<FaceId, Font>);

impl Fonts {
    pub fn insert(&mut self, face: FaceId, font: Font) {
        self.0.insert(face, font);
    }

    fn get(&self, face: FaceId) -> Option<&Font> {
        self.0.get(&face)
    }

    pub(crate) fn get_face(&self, face: FaceId) -> Option<&Font> {
        self.get(face)
    }

    /// The face and glyph that draw `ch` in `face`: its own file, or the
    /// fallback for scripts the family lacks. `.notdef` if neither has it.
    fn resolve(&self, face: FaceId, ch: char) -> (FaceId, u16, bool) {
        let (file, _) = face.file_for(ch);
        for ch in [Some(ch), stand_in(ch)].into_iter().flatten() {
            for candidate in [file, face] {
                if let Some(glyph) = self.get(candidate).and_then(|f| f.glyph(ch)) {
                    return (candidate, glyph, true);
                }
            }
        }
        (face, 0, false)
    }
}

/// A character drawn in place of one the fonts lack: the hyphen for its
/// non-breaking and Unicode variants, the space for the typographic spaces.
fn stand_in(ch: char) -> Option<char> {
    match ch {
        '\u{2010}' | '\u{2011}' => Some('-'),
        '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => Some(' '),
        _ => None,
    }
}

/// A laid-out page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    /// Filled rectangles, drawn before the text.
    pub rects: Vec<Rect>,
    pub runs: Vec<TextRun>,
}

/// Glyphs of one face, size and colour on one baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub face: FaceId,
    pub size: f32,
    pub color: [u8; 3],
    /// Start of the baseline, from the page's top-left corner.
    pub x: f32,
    pub y: f32,
    pub char_spacing: f32,
    /// Glyph id, and space added after the glyph beyond its advance (justification).
    pub glyphs: Vec<(u16, f32)>,
}

/// A filled rectangle; `y` is its top, from the top of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: [u8; 3],
}

/// Pages, plus each glyph's text for the PDF's `ToUnicode` maps.
#[derive(Debug, Default)]
pub struct Layout {
    pub pages: Vec<Page>,
    pub text: BTreeMap<FaceId, BTreeMap<u16, char>>,
    /// Characters no loaded font has (drawn as `.notdef`).
    pub missing: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Glyph,
    Space,
    Tab,
    LineBreak,
    PageBreak,
    /// Draws nothing and takes no room, but keeps its line-breaking class
    /// (zero-width space, word joiner, soft hyphen).
    Invisible,
}

/// One character of a paragraph, measured.
#[derive(Debug, Clone, Copy)]
struct Item<'a> {
    kind: Kind,
    face: FaceId,
    glyph: u16,
    /// Width at its size, plus character spacing (0 for tabs: set per line).
    width: f32,
    style: &'a RunStyle,
    size: f32,
    rise: f32,
    /// A line may break before this item / must break before it.
    allowed: bool,
    mandatory: bool,
}

/// A line of items `[start, end)`, with trailing spaces from `content_end`.
#[derive(Debug, Clone)]
struct Line {
    start: usize,
    content_end: usize,
    end: usize,
    /// Item x offsets from the line's start and measured widths (tabs
    /// included), and the width without trailing spaces.
    xs: Vec<f32>,
    ws: Vec<f32>,
    width: f32,
    /// Ends with a page break / is the paragraph's last line.
    page_break: bool,
    last: bool,
}

/// Metrics of a style for line height: (ascent incl. line gap, descent), in points.
fn metrics(fonts: &Fonts, style: &RunStyle) -> (f32, f32) {
    match fonts.get(style.face) {
        Some(f) => {
            let descent = -f.scale(f.descender, style.size);
            (
                f.scale(f.ascender, style.size) + f.scale(f.line_gap, style.size),
                descent,
            )
        }
        None => (style.size * 0.9, style.size * 0.25),
    }
}

/// Measure a paragraph's characters and find its break opportunities.
fn items<'a>(fonts: &Fonts, paragraph: &'a Paragraph, layout: &mut Layout) -> Vec<Item<'a>> {
    let mut items = Vec::new();
    let mut text = String::new();
    for inline in &paragraph.inlines {
        let (kind_text, style): (&str, &RunStyle) = match inline {
            Inline::Text(t, s) => (t, s),
            Inline::Tab(s) => ("\t", s),
            Inline::LineBreak => ("\n", &paragraph.mark),
            Inline::PageBreak => ("\n", &paragraph.mark),
        };
        let (size, rise) = match style.baseline {
            Baseline::Normal => (style.size, 0.0),
            Baseline::Superscript => (style.size * SCRIPT_SIZE, style.size * SUPER_RISE),
            Baseline::Subscript => (style.size * SCRIPT_SIZE, style.size * SUB_RISE),
        };
        for ch in kind_text.chars() {
            let kind = match (inline, ch) {
                (Inline::Tab(_), _) => Kind::Tab,
                (Inline::LineBreak, _) => Kind::LineBreak,
                (Inline::PageBreak, _) => Kind::PageBreak,
                (_, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}') => {
                    Kind::Invisible
                }
                (_, ' ') => Kind::Space,
                _ => Kind::Glyph,
            };
            let (face, glyph, width) = if matches!(kind, Kind::Glyph | Kind::Space) {
                {
                    let (face, glyph, found) = fonts.resolve(style.face, ch);
                    if !found {
                        layout.missing += 1;
                    }
                    layout
                        .text
                        .entry(face)
                        .or_default()
                        .entry(glyph)
                        .or_insert(ch);
                    let advance = fonts
                        .get(face)
                        .map_or(size * 0.5, |f| f.advance_pt(glyph, size));
                    (face, glyph, advance + style.char_spacing)
                }
            } else {
                (style.face, 0, 0.0)
            };
            text.push(ch);
            items.push(Item {
                kind,
                face,
                glyph,
                width,
                style,
                size,
                rise,
                allowed: false,
                mandatory: false,
            });
        }
    }
    // Opportunities are byte offsets into `text`, one item per character.
    let starts: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
    for (byte, opportunity) in linebreaks(&text) {
        if let Some(item) = starts
            .binary_search(&byte)
            .ok()
            .and_then(|i| items.get_mut(i))
        {
            item.allowed = true;
            item.mandatory = opportunity == BreakOpportunity::Mandatory;
        }
    }
    items
}

/// Break items into lines `width` wide (first line: `first_width`).
/// `origin(first)` is the line start from the text area's left edge, for tab stops.
fn break_lines(
    items: &[Item],
    avail: [f32; 2],
    origin: [f32; 2],
    tab_stop: f32,
    indent_left: f32,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start < items.len() || lines.is_empty() {
        let first = lines.is_empty();
        let slot = usize::from(!first);
        let (width, left) = (
            avail.get(slot).copied().unwrap_or(0.0),
            origin.get(slot).copied().unwrap_or(0.0),
        );
        let mut xs = Vec::new();
        let mut ws = Vec::new();
        let mut x = 0.0f32;
        let mut last_ok = None;
        let mut end = items.len();
        let mut page_break = false;
        let mut i = start;
        while let Some(item) = items.get(i) {
            if i > start && item.mandatory {
                end = i;
                break;
            }
            if i > start && item.allowed {
                last_ok = Some(i);
            }
            let w = if item.kind == Kind::Tab {
                let pos = left + x;
                // A hanging indent is also a tab stop for the first line.
                if first && pos < indent_left - 0.01 {
                    indent_left - pos
                } else {
                    let stop = ((pos + 0.01) / tab_stop.max(1.0)).floor() * tab_stop.max(1.0)
                        + tab_stop.max(1.0);
                    stop - pos
                }
            } else {
                item.width
            };
            if i > start && item.kind != Kind::Space && x + w > width + 0.01 {
                end = last_ok.unwrap_or(i);
                break;
            }
            xs.push(x);
            ws.push(w);
            x += w;
            if matches!(item.kind, Kind::LineBreak | Kind::PageBreak) {
                page_break = item.kind == Kind::PageBreak;
                end = i + 1;
                break;
            }
            i += 1;
        }
        xs.truncate(end - start);
        ws.truncate(end - start);
        let mut content_end = end;
        while content_end > start
            && items.get(content_end - 1).is_some_and(|it| {
                matches!(it.kind, Kind::Space | Kind::LineBreak | Kind::PageBreak)
            })
        {
            content_end -= 1;
        }
        let width_used = if content_end > start {
            let last = content_end - 1 - start;
            xs.get(last).copied().unwrap_or(0.0) + ws.get(last).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        lines.push(Line {
            start,
            content_end,
            end,
            xs,
            ws,
            width: width_used,
            page_break,
            last: false,
        });
        if end == start {
            break;
        }
        start = end;
    }
    // A break ending the paragraph leaves the paragraph mark on a line of its own.
    if items
        .last()
        .is_some_and(|it| matches!(it.kind, Kind::LineBreak | Kind::PageBreak))
    {
        let end = items.len();
        lines.push(Line {
            start: end,
            content_end: end,
            end,
            xs: Vec::new(),
            ws: Vec::new(),
            width: 0.0,
            page_break: false,
            last: false,
        });
    }
    if let Some(line) = lines.last_mut() {
        line.last = true;
    }
    lines
}

/// Height of a line and its baseline from the line's top.
fn line_height(
    fonts: &Fonts,
    items: &[Item],
    line: &Line,
    mark: Option<&RunStyle>,
    spacing: LineSpacing,
) -> (f32, f32) {
    let mut ascent = 0.0f32;
    let mut descent = 0.0f32;
    let styles = items
        .get(line.start..line.end)
        .unwrap_or(&[])
        .iter()
        .map(|it| it.style)
        .chain(mark);
    for style in styles {
        let (a, d) = metrics(fonts, style);
        ascent = ascent.max(a);
        descent = descent.max(d);
    }
    let natural = ascent + descent;
    let height = match spacing {
        LineSpacing::Multiple(m) => natural * m,
        LineSpacing::Exact(h) => h,
        LineSpacing::AtLeast(h) => natural.max(h),
    };
    (height, height - descent)
}

struct Pager {
    pages: Vec<Page>,
    setup: PageSetup,
    y: f32,
    /// Nothing placed on the current page yet.
    empty: bool,
    /// The current page started because the previous one was full.
    natural: bool,
}

impl Pager {
    fn new_page(&mut self, setup: PageSetup, natural: bool) {
        self.setup = setup;
        self.pages.push(Page {
            width: setup.width,
            height: setup.height,
            rects: Vec::new(),
            runs: Vec::new(),
        });
        self.y = setup.top;
        self.empty = true;
        self.natural = natural;
    }

    fn limit(&self) -> f32 {
        self.setup.height - self.setup.bottom
    }

    fn page(&mut self) -> Option<&mut Page> {
        self.pages.last_mut()
    }
}

/// Lay out a document with the given fonts.
pub fn layout(document: &Document, fonts: &Fonts) -> Layout {
    let mut layout = Layout::default();
    let first = document
        .sections
        .first()
        .map(|s| s.page)
        .unwrap_or_default();
    let mut pager = Pager {
        pages: Vec::new(),
        setup: first,
        y: 0.0,
        empty: true,
        natural: false,
    };
    pager.new_page(first, false);
    for (index, section) in document.sections.iter().enumerate() {
        let same_size =
            section.page.width == pager.setup.width && section.page.height == pager.setup.height;
        if index > 0 && (section.new_page || !same_size) && !pager.empty {
            pager.new_page(section.page, false);
        } else {
            pager.setup = section.page;
            if pager.empty {
                pager.y = section.page.top;
                if let Some(page) = pager.page() {
                    (page.width, page.height) = (section.page.width, section.page.height);
                }
            }
        }
        let paragraphs: Vec<&Paragraph> =
            section.blocks.iter().map(|Block::Paragraph(p)| p).collect();
        for (i, paragraph) in paragraphs.iter().enumerate() {
            let style = &paragraph.style;
            let same = |other: Option<&&Paragraph>| {
                style.contextual_spacing
                    && other.is_some_and(|o| {
                        o.style.style_id.is_some() && o.style.style_id == style.style_id
                    })
            };
            let before = if same(i.checked_sub(1).and_then(|p| paragraphs.get(p))) {
                0.0
            } else {
                style.space_before
            };
            let after = if same(paragraphs.get(i + 1)) {
                0.0
            } else {
                style.space_after
            };
            place_paragraph(&mut pager, &mut layout, fonts, paragraph, before, after);
        }
    }
    layout.pages = pager.pages;
    layout
}

fn place_paragraph(
    pager: &mut Pager,
    layout: &mut Layout,
    fonts: &Fonts,
    paragraph: &Paragraph,
    before: f32,
    after: f32,
) {
    let style = &paragraph.style;
    if style.page_break_before && !pager.empty {
        pager.new_page(pager.setup, false);
    }
    let setup = pager.setup;
    let text_width = setup.width - setup.left - setup.right;
    let items = items(fonts, paragraph, layout);
    let base = text_width - style.indent_left - style.indent_right;
    let lines = break_lines(
        &items,
        [base - style.first_line, base],
        [style.indent_left + style.first_line, style.indent_left],
        setup.tab_stop,
        style.indent_left,
    );
    let heights: Vec<(f32, f32)> = lines
        .iter()
        .map(|line| {
            line_height(
                fonts,
                &items,
                line,
                line.last.then_some(&paragraph.mark),
                style.line,
            )
        })
        .collect();

    // Space before is dropped at the top of a page the text flowed onto.
    if !(pager.empty && pager.natural) {
        pager.y += before;
    }
    let mut index = 0;
    while index < lines.len() {
        let mut fit = 0;
        let mut y = pager.y;
        for &(h, _) in heights.get(index..).unwrap_or(&[]) {
            if y + h > pager.limit() + 0.01 {
                break;
            }
            y += h;
            fit += 1;
        }
        // Widow and orphan rules apply within the lines up to a hard page break.
        let segment_start = lines
            .get(..index)
            .unwrap_or(&[])
            .iter()
            .rposition(|l| l.page_break)
            .map_or(0, |p| p + 1);
        let segment_end = lines
            .get(index..)
            .unwrap_or(&[])
            .iter()
            .position(|l| l.page_break)
            .map_or(lines.len(), |p| index + p + 1);
        let remaining = segment_end - index;
        let mut count = fit.min(remaining);
        if count < remaining && style.widow_control && remaining >= 2 {
            if remaining - count == 1 {
                count -= 1; // a lone last line at the top of the next page
            }
            if index == segment_start && count == 1 {
                count = 0; // a lone first line at the bottom of the page
            }
        }
        if count == 0 && pager.empty {
            count = fit.max(1); // a line taller than the page still goes somewhere
        }
        for line_index in index..index + count {
            let (Some(line), Some(&(height, baseline))) =
                (lines.get(line_index), heights.get(line_index))
            else {
                break;
            };
            let top = pager.y;
            emit_line(pager, &items, line, style, setup, top + baseline);
            pager.y += height;
            pager.empty = false;
            if line.page_break {
                pager.new_page(pager.setup, false);
            }
        }
        index += count;
        // A hard break already started the page; fit is measured afresh there.
        let broke = index > 0 && lines.get(index - 1).is_some_and(|l| l.page_break);
        if index < lines.len() && !broke {
            pager.new_page(pager.setup, true);
        }
    }
    pager.y += after;
}

fn emit_line(
    pager: &mut Pager,
    items: &[Item],
    line: &Line,
    style: &ParagraphStyle,
    setup: PageSetup,
    baseline: f32,
) {
    let first = line.start == 0;
    let indent = style.indent_left + if first { style.first_line } else { 0.0 };
    let avail = setup.width
        - setup.left
        - setup.right
        - style.indent_left
        - style.indent_right
        - if first { style.first_line } else { 0.0 };
    let slack = (avail - line.width).max(0.0);
    let content = items.get(line.start..line.content_end).unwrap_or(&[]);
    // Only spaces after the last tab stretch.
    let after_tab = content
        .iter()
        .rposition(|it| it.kind == Kind::Tab)
        .map_or(0, |p| p + 1);
    let spaces = content
        .iter()
        .skip(after_tab)
        .filter(|it| it.kind == Kind::Space)
        .count();
    let (offset, stretch) = match style.align {
        Align::Center => (slack / 2.0, 0.0),
        Align::Right => (slack, 0.0),
        Align::Justify if !line.last && !line.page_break && spaces > 0 => {
            (0.0, slack / spaces as f32)
        }
        _ => (0.0, 0.0),
    };
    let x0 = setup.left + indent + offset;
    let Some(page) = pager.page() else { return };
    let mut extra = 0.0;
    let mut current: Option<TextRun> = None;
    for (n, item) in content.iter().enumerate() {
        let x = x0 + line.xs.get(n).copied().unwrap_or(0.0) + extra;
        if item.kind == Kind::Invisible {
            continue;
        }
        if item.kind == Kind::Tab {
            page.runs.extend(current.take());
            continue;
        }
        let s = item.style;
        let width = line.ws.get(n).copied().unwrap_or(item.width);
        if let Some(background) = s.background {
            let (ascent, descent) = (item.size * 0.9, item.size * 0.25);
            push_rect(
                &mut page.rects,
                Rect {
                    x,
                    y: baseline - item.rise - ascent,
                    width: width
                        + if item.kind == Kind::Space && n >= after_tab {
                            stretch
                        } else {
                            0.0
                        },
                    height: ascent + descent,
                    color: background,
                },
            );
        }
        let same_run = current.as_ref().is_some_and(|r| {
            r.face == item.face
                && r.size == item.size
                && r.color == s.color
                && r.char_spacing == s.char_spacing
                && (r.y - (baseline - item.rise)).abs() < 0.001
        });
        if !same_run {
            page.runs.extend(current.take());
            current = Some(TextRun {
                face: item.face,
                size: item.size,
                color: s.color,
                x,
                y: baseline - item.rise,
                char_spacing: s.char_spacing,
                glyphs: Vec::new(),
            });
        }
        let gap = if item.kind == Kind::Space && n >= after_tab {
            stretch
        } else {
            0.0
        };
        if let Some(run) = current.as_mut() {
            run.glyphs.push((item.glyph, gap));
        }
        extra += gap;
        let decorations = [(s.underline, -0.12f32), (s.strike, 0.28)];
        for (on, at) in decorations {
            if on {
                push_rect(
                    &mut page.rects,
                    Rect {
                        x,
                        y: baseline - item.rise - at * item.size - item.size * 0.035,
                        width: width + gap,
                        height: item.size * 0.07,
                        color: s.color,
                    },
                );
            }
        }
    }
    page.runs.extend(current.take());
}

/// Add a rect, extending the last one when it continues it in the same colour.
fn push_rect(rects: &mut Vec<Rect>, rect: Rect) {
    if let Some(last) = rects.last_mut() {
        if last.color == rect.color
            && (last.y - rect.y).abs() < 0.001
            && (last.height - rect.height).abs() < 0.001
            && (last.x + last.width - rect.x).abs() < 0.01
        {
            last.width += rect.width;
            return;
        }
    }
    rects.push(rect);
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
    use crate::model::ParagraphStyle;
    use crate::test_util::{body, document, font, paragraph};

    const LOREM: &str = "Typesetting fills each line with as many words as fit, then starts the next line with the word that did not fit. ";

    fn fonts() -> Fonts {
        let mut fonts = Fonts::default();
        let face = body().face;
        fonts.insert(face, font(face, false));
        fonts
    }

    fn run_text(fonts: &Fonts, run: &TextRun) -> f32 {
        let font = fonts.get(run.face).unwrap();
        run.glyphs
            .iter()
            .map(|&(g, gap)| font.advance_pt(g, run.size) + gap)
            .sum()
    }

    /// Baselines of the first page, one per line, with each line's runs' x extent.
    fn lines(layout: &Layout, fonts: &Fonts) -> Vec<(f32, f32, f32)> {
        let mut out: Vec<(f32, f32, f32)> = Vec::new();
        for run in &layout.pages[0].runs {
            let end = run.x + run_text(fonts, run);
            match out.last_mut() {
                Some(line) if (line.0 - run.y).abs() < 0.01 => line.2 = line.2.max(end),
                _ => out.push((run.y, run.x, end)),
            }
        }
        out
    }

    #[test]
    fn fills_lines_greedily_within_the_margins() {
        let fonts = fonts();
        let doc = document(vec![paragraph(&LOREM.repeat(4), ParagraphStyle::default())]);
        let laid = layout(&doc, &fonts);
        let lines = lines(&laid, &fonts);
        assert!(lines.len() >= 4);
        for &(_, x, end) in &lines {
            assert_eq!(x, 72.0);
            assert!(end <= 540.01, "line ends at {end}");
        }
        // Greedy: each line but the last is long enough that the next word wouldn't fit.
        assert!(lines[..lines.len() - 1]
            .iter()
            .all(|&(_, _, end)| end > 480.0));
        // Calibri 11 pt single spacing: lines 13.43 pt apart.
        assert!((lines[1].0 - lines[0].0 - 13.43).abs() < 0.01);
    }

    #[test]
    fn justifies_every_line_but_the_last() {
        let fonts = fonts();
        let style = ParagraphStyle {
            align: Align::Justify,
            ..ParagraphStyle::default()
        };
        let laid = layout(&document(vec![paragraph(&LOREM.repeat(3), style)]), &fonts);
        let lines = lines(&laid, &fonts);
        for &(_, _, end) in &lines[..lines.len() - 1] {
            assert!((end - 540.0).abs() < 0.05, "justified line ends at {end}");
        }
        assert!(lines.last().unwrap().2 < 530.0);
    }

    #[test]
    fn centers_and_right_aligns() {
        let fonts = fonts();
        for (align, check) in [(Align::Center, 0usize), (Align::Right, 1)] {
            let laid = layout(
                &document(vec![paragraph(
                    "Title",
                    ParagraphStyle {
                        align,
                        ..ParagraphStyle::default()
                    },
                )]),
                &fonts,
            );
            let (_, x, end) = lines(&laid, &fonts)[0];
            if check == 0 {
                assert!(((x - 72.0) - (540.0 - end)).abs() < 0.01);
            } else {
                assert!((end - 540.0).abs() < 0.01);
            }
        }
    }

    #[test]
    fn tabs_go_to_the_next_default_stop() {
        let fonts = fonts();
        let p = Paragraph {
            style: ParagraphStyle::default(),
            inlines: vec![
                Inline::Text("ab".into(), body()),
                Inline::Tab(body()),
                Inline::Text("c".into(), body()),
            ],
            mark: body(),
        };
        let laid = layout(&document(vec![p]), &fonts);
        let runs = &laid.pages[0].runs;
        assert_eq!(runs.len(), 2);
        assert!((runs[1].x - (72.0 + 36.0)).abs() < 0.01);
    }

    #[test]
    fn breaks_a_word_longer_than_the_line() {
        let fonts = fonts();
        let laid = layout(
            &document(vec![paragraph(&"x".repeat(200), ParagraphStyle::default())]),
            &fonts,
        );
        let lines = lines(&laid, &fonts);
        assert!(lines.len() >= 2);
        assert!(lines.iter().all(|&(_, _, end)| end <= 540.01));
    }

    #[test]
    fn line_breaks_and_page_breaks() {
        let fonts = fonts();
        let p = Paragraph {
            style: ParagraphStyle::default(),
            inlines: vec![
                Inline::Text("one".into(), body()),
                Inline::LineBreak,
                Inline::Text("two".into(), body()),
                Inline::PageBreak,
                Inline::Text("three".into(), body()),
            ],
            mark: body(),
        };
        let laid = layout(&document(vec![p]), &fonts);
        assert_eq!(laid.pages.len(), 2);
        assert_eq!(laid.pages[0].runs.len(), 2);
        assert!(laid.pages[0].runs[1].y > laid.pages[0].runs[0].y);
        assert_eq!(laid.pages[1].runs[0].y, laid.pages[0].runs[0].y);
    }

    /// A paragraph of `n` lines, forced by line breaks.
    fn lines_paragraph(n: usize) -> Paragraph {
        let mut inlines = Vec::new();
        for i in 0..n {
            if i > 0 {
                inlines.push(Inline::LineBreak);
            }
            inlines.push(Inline::Text(format!("line {i}"), body()));
        }
        Paragraph {
            style: ParagraphStyle::default(),
            inlines,
            mark: body(),
        }
    }

    /// Lines on each page.
    fn per_page(paragraphs: Vec<Paragraph>) -> Vec<usize> {
        layout(&document(paragraphs), &fonts())
            .pages
            .iter()
            .map(|p| p.runs.len())
            .collect()
    }

    #[test]
    fn flows_onto_new_pages() {
        // 648 pt of text area holds 48 lines of 13.43 pt.
        assert_eq!(per_page(vec![lines_paragraph(100)]), [48, 48, 4]);
    }

    #[test]
    fn keeps_single_lines_off_page_edges() {
        let filler = |n| {
            (0..n)
                .map(|_| paragraph("filler", ParagraphStyle::default()))
                .collect::<Vec<_>>()
        };
        // 3 lines, 2 fit: moving one would leave one behind, so all three move.
        assert_eq!(
            per_page([filler(46), vec![lines_paragraph(3)]].concat()),
            [46, 3]
        );
        // 4 lines, 3 fit: one moves with the last, two and two.
        assert_eq!(
            per_page([filler(45), vec![lines_paragraph(4)]].concat()),
            [47, 2]
        );
        // 5 lines, 1 fits: no lone first line.
        assert_eq!(
            per_page([filler(47), vec![lines_paragraph(5)]].concat()),
            [47, 5]
        );
        // Without widow control, lines fill the page.
        let mut free = lines_paragraph(3);
        free.style.widow_control = false;
        assert_eq!(per_page([filler(46), vec![free]].concat()), [48, 1]);
    }

    /// `before` lines, a page break, then `after` lines, in one paragraph.
    fn broken_paragraph(before: usize, after: usize, widow_control: bool) -> Paragraph {
        let mut p = lines_paragraph(before + after);
        let at = (2 * before).saturating_sub(1); // the line break after line `before`
        p.inlines[at] = Inline::PageBreak;
        p.style.widow_control = widow_control;
        p
    }

    #[test]
    fn measures_fit_again_after_a_page_break_in_a_paragraph() {
        let filler = |n| {
            (0..n)
                .map(|_| paragraph("filler", ParagraphStyle::default()))
                .collect::<Vec<_>>()
        };
        // The 9 lines after the break all fit on the new page.
        assert_eq!(
            per_page([filler(44), vec![broken_paragraph(1, 9, true)]].concat()),
            [45, 9]
        );
        // A break on the page's last line starts one page, not two.
        assert_eq!(
            per_page([filler(47), vec![broken_paragraph(1, 1, false)]].concat()),
            [48, 1]
        );
        // Widow and orphan rules don't reach across the break.
        assert_eq!(
            per_page([filler(47), vec![broken_paragraph(1, 1, true)]].concat()),
            [48, 1]
        );
    }

    #[test]
    fn a_closing_break_leaves_the_mark_on_its_own_line() {
        let fonts = fonts();
        let closed = Paragraph {
            inlines: vec![Inline::Text("x".into(), body()), Inline::LineBreak],
            ..paragraph("", ParagraphStyle::default())
        };
        let laid = layout(
            &document(vec![closed, paragraph("y", ParagraphStyle::default())]),
            &fonts,
        );
        let runs = &laid.pages[0].runs;
        assert!((runs[1].y - runs[0].y - 2.0 * 13.43).abs() < 0.01);
    }

    #[test]
    fn breaks_at_zero_width_spaces_without_drawing_them() {
        let fonts = fonts();
        let text = format!("{}\u{200B}{}", "a".repeat(80), "b".repeat(80));
        let laid = layout(
            &document(vec![paragraph(&text, ParagraphStyle::default())]),
            &fonts,
        );
        let runs = &laid.pages[0].runs;
        assert_eq!(runs.len(), 2);
        assert_eq!((runs[0].glyphs.len(), runs[1].glyphs.len()), (80, 80));
    }

    #[test]
    fn draws_missing_hyphens_and_spaces_with_stand_ins() {
        let laid = layout(
            &document(vec![paragraph(
                "non\u{2011}breaking thin\u{2009}space",
                ParagraphStyle::default(),
            )]),
            &fonts(),
        );
        assert_eq!(laid.missing, 0);
    }

    #[test]
    fn draws_one_underline_per_stretch() {
        let fonts = fonts();
        let underlined = RunStyle {
            underline: true,
            ..body()
        };
        let p = Paragraph {
            inlines: vec![Inline::Text("underlined words".into(), underlined)],
            ..paragraph("", ParagraphStyle::default())
        };
        let laid = layout(&document(vec![p]), &fonts);
        assert_eq!(laid.pages[0].rects.len(), 1);
    }

    #[test]
    fn space_before_and_after_add_up_and_contextual_spacing_drops_them() {
        let fonts = fonts();
        let spaced = ParagraphStyle {
            space_before: 10.0,
            space_after: 6.0,
            style_id: Some("List".into()),
            ..ParagraphStyle::default()
        };
        let laid = layout(
            &document(vec![
                paragraph("a", spaced.clone()),
                paragraph("b", spaced.clone()),
            ]),
            &fonts,
        );
        let ys: Vec<f32> = laid.pages[0].runs.iter().map(|r| r.y).collect();
        assert!((ys[1] - ys[0] - (13.43 + 16.0)).abs() < 0.01);

        let contextual = ParagraphStyle {
            contextual_spacing: true,
            ..spaced
        };
        let laid = layout(
            &document(vec![
                paragraph("a", contextual.clone()),
                paragraph("b", contextual),
            ]),
            &fonts,
        );
        let ys: Vec<f32> = laid.pages[0].runs.iter().map(|r| r.y).collect();
        assert!((ys[1] - ys[0] - 13.43).abs() < 0.01);
    }
}
