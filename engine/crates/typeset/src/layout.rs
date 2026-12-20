//! Line breaking and pagination.
//!
//! Lines are filled greedily, as Word does: a word goes on the line if it
//! fits, otherwise it starts the next one. Knuth–Plass would choose better
//! breaks, but not Word's. Break opportunities follow Unicode line breaking
//! (UAX #14); spaces at the end of a line hang into the margin.

use crate::font::{FaceId, Font};
use crate::model::{
    Align, Baseline, Block, Document, Inline, LineSpacing, PageSetup, Paragraph, ParagraphStyle,
    RunStyle, TabAlign, TabStop,
};
use std::collections::{BTreeMap, HashMap, VecDeque};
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
    /// (zero-width space, word joiner).
    Invisible,
    /// Invisible, except as a hyphen at the end of a line broken after it.
    SoftHyphen,
}

/// One character of a paragraph, measured.
#[derive(Debug, Clone, Copy)]
struct Item<'a> {
    kind: Kind,
    ch: char,
    face: FaceId,
    glyph: u16,
    /// Width at its size, plus character spacing (0 for tabs: set per line).
    width: f32,
    /// Width of the hyphen a soft hyphen shows at a line end.
    hyphen: f32,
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
    /// Tabs drawn with a leader: offset from `start`, and the character.
    leaders: Vec<(usize, char)>,
    /// Ends at a soft hyphen, drawn as a hyphen.
    hyphen: bool,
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
                (_, '\u{AD}') => Kind::SoftHyphen,
                (_, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}') => Kind::Invisible,
                (_, ' ') => Kind::Space,
                _ => Kind::Glyph,
            };
            let advance = |face: FaceId, glyph: u16| {
                fonts
                    .get(face)
                    .map_or(size * 0.5, |f| f.advance_pt(glyph, size))
                    + style.char_spacing
            };
            let (face, glyph, width, hyphen) = match kind {
                Kind::Glyph | Kind::Space => {
                    let (face, glyph, found) = fonts.resolve(style.face, ch);
                    if !found {
                        layout.missing += 1;
                    }
                    record(&mut layout.text, face, glyph, ch);
                    (face, glyph, advance(face, glyph), 0.0)
                }
                // Registered for `ToUnicode` only where a line ends with it.
                Kind::SoftHyphen => match fonts.resolve(style.face, '-') {
                    (face, glyph, true) => (face, glyph, 0.0, advance(face, glyph)),
                    _ => (style.face, 0, 0.0, 0.0),
                },
                _ => (style.face, 0, 0.0, 0.0),
            };
            text.push(ch);
            items.push(Item {
                kind,
                ch,
                face,
                glyph,
                width,
                hyphen,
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

/// Where lines of a paragraph go, from the left edge of the text area.
struct Frame<'a> {
    /// Width of the first line and of the others.
    avail: [f32; 2],
    /// Start of the first line and of the others.
    origin: [f32; 2],
    indent_left: f32,
    tabs: &'a [TabStop],
    tab_stop: f32,
}

impl Frame<'_> {
    /// The stop a tab at `pos` goes to: the next custom stop, the hanging
    /// indent on the first line, or the next default stop after the custom ones.
    fn stop(&self, pos: f32, first: bool) -> TabStop {
        let custom = self
            .tabs
            .iter()
            .filter(|t| t.pos > pos + 0.01)
            .min_by(|a, b| a.pos.total_cmp(&b.pos));
        let hanging = (first && self.indent_left > pos + 0.01).then_some(TabStop {
            pos: self.indent_left,
            align: TabAlign::Left,
            leader: None,
        });
        custom
            .copied()
            .into_iter()
            .chain(hanging)
            .min_by(|a, b| a.pos.total_cmp(&b.pos))
            .unwrap_or_else(|| {
                let interval = self.tab_stop.max(1.0);
                let from = self.tabs.iter().map(|t| t.pos).fold(pos, f32::max);
                TabStop {
                    pos: ((from + 0.01) / interval).floor() * interval + interval,
                    align: TabAlign::Left,
                    leader: None,
                }
            })
    }
}

/// Width of the text after a tab, up to the next tab or break; for a
/// decimal stop, up to the first `.`.
fn segment(items: &[Item], decimal: bool) -> f32 {
    items
        .iter()
        .take_while(|it| {
            !matches!(it.kind, Kind::Tab | Kind::LineBreak | Kind::PageBreak)
                && !(decimal && it.ch == '.')
        })
        .map(|it| it.width)
        .sum()
}

/// Break items into lines within `frame`.
fn break_lines(items: &[Item], frame: &Frame) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start < items.len() || lines.is_empty() {
        let first = lines.is_empty();
        let slot = usize::from(!first);
        let (width, left) = (
            frame.avail.get(slot).copied().unwrap_or(0.0),
            frame.origin.get(slot).copied().unwrap_or(0.0),
        );
        let mut xs = Vec::new();
        let mut ws = Vec::new();
        let mut leaders = Vec::new();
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
                // Breaking after a soft hyphen needs room for the hyphen.
                let hyphen = items
                    .get(i - 1)
                    .filter(|it| it.kind == Kind::SoftHyphen)
                    .map_or(0.0, |it| it.hyphen);
                if x + hyphen <= width + 0.01 {
                    last_ok = Some(i);
                }
            }
            let w = if item.kind == Kind::Tab {
                let pos = left + x;
                let stop = frame.stop(pos, first);
                let rest = items.get(i + 1..).unwrap_or(&[]);
                let w = match stop.align {
                    TabAlign::Left => stop.pos - pos,
                    TabAlign::Center => stop.pos - pos - segment(rest, false) / 2.0,
                    TabAlign::Right => stop.pos - pos - segment(rest, false),
                    TabAlign::Decimal => stop.pos - pos - segment(rest, true),
                }
                .max(0.0);
                if let Some(leader) = stop.leader.filter(|_| w > 0.0) {
                    leaders.push((i - start, leader));
                }
                w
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
        leaders.retain(|&(n, _)| n < end - start);
        let mut content_end = end;
        while content_end > start
            && items.get(content_end - 1).is_some_and(|it| {
                matches!(it.kind, Kind::Space | Kind::LineBreak | Kind::PageBreak)
            })
        {
            content_end -= 1;
        }
        let content_width = if content_end > start {
            let last = content_end - 1 - start;
            xs.get(last).copied().unwrap_or(0.0) + ws.get(last).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        // Ending at a soft hyphen shows a hyphen, if it fits: a word broken
        // there only because nothing else fit goes without.
        let hyphen_width = items
            .get(content_end.wrapping_sub(1))
            .filter(|it| {
                end < items.len()
                    && content_end == end
                    && content_end > start
                    && it.kind == Kind::SoftHyphen
                    && it.hyphen > 0.0
                    && content_width + it.hyphen <= width + 0.01
            })
            .map(|it| it.hyphen);
        let hyphen = hyphen_width.is_some();
        let width_used = content_width + hyphen_width.unwrap_or(0.0);
        lines.push(Line {
            start,
            content_end,
            end,
            xs,
            ws,
            width: width_used,
            leaders,
            hyphen,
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
            leaders: Vec::new(),
            hyphen: false,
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

/// A paragraph broken into lines, ready to place.
struct Measured<'a> {
    paragraph: &'a Paragraph,
    items: Vec<Item<'a>>,
    lines: Vec<Line>,
    /// Height and baseline of each line.
    heights: Vec<(f32, f32)>,
    before: f32,
    after: f32,
}

impl Measured<'_> {
    fn height(&self) -> f32 {
        self.before + self.heights.iter().map(|&(h, _)| h).sum::<f32>() + self.after
    }
}

fn measure<'a>(
    fonts: &Fonts,
    layout: &mut Layout,
    setup: PageSetup,
    paragraph: &'a Paragraph,
    before: f32,
    after: f32,
) -> Measured<'a> {
    let style = &paragraph.style;
    let items = items(fonts, paragraph, layout);
    let base = setup.width - setup.left - setup.right - style.indent_left - style.indent_right;
    let lines = break_lines(
        &items,
        &Frame {
            avail: [base - style.first_line, base],
            origin: [style.indent_left + style.first_line, style.indent_left],
            indent_left: style.indent_left,
            tabs: &style.tabs,
            tab_stop: setup.tab_stop,
        },
    );
    let heights = lines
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
    Measured {
        paragraph,
        items,
        lines,
        heights,
        before,
        after,
    }
}

/// Lines at the start or end of a paragraph that can't be parted: with
/// widow control, two, or all of a paragraph too short to split.
fn unsplit_lines(style: &ParagraphStyle, lines: usize) -> usize {
    match (style.widow_control, lines) {
        (true, 0..=3) => lines,
        (true, _) => 2,
        (false, _) => lines.min(1),
    }
}

/// Height that must fit on the page for the first paragraph of `chain` to
/// start there, when keep rules apply: a paragraph kept together whole;
/// paragraphs kept with the next, through the start of the one after.
/// `None` when nothing needs to move: no rule, or a first paragraph that
/// may split (keep with next only binds its last lines).
fn kept_height(chain: &[Measured]) -> Option<f32> {
    let style = &chain.first()?.paragraph.style;
    if !style.keep_next && !style.keep_lines {
        return None;
    }
    let mut height = 0.0;
    for (n, m) in chain.iter().enumerate() {
        let style = &m.paragraph.style;
        // A page break before ends the chain: the break moves it anyway.
        if n > 0 && style.page_break_before {
            break;
        }
        let all = m.lines.len();
        let head = unsplit_lines(style, all);
        let whole = style.keep_lines || head == all;
        if n == 0 && !whole {
            return None;
        }
        let (mut count, more) = if whole {
            (all, style.keep_next)
        } else {
            (head, false)
        };
        // A hard page break ends what has to stay together.
        let broken = m
            .lines
            .iter()
            .take(count)
            .position(|l| l.page_break)
            .map(|p| count = p + 1)
            .is_some();
        height += m.before + m.heights.iter().take(count).map(|&(h, _)| h).sum::<f32>();
        if !more || broken {
            break;
        }
        height += m.after;
    }
    Some(height)
}

/// Space before and after paragraph `i`, less what contextual spacing drops.
fn spacing(paragraphs: &[&Paragraph], i: usize) -> (f32, f32) {
    let Some(style) = paragraphs.get(i).map(|p| &p.style) else {
        return (0.0, 0.0);
    };
    let same = |other: Option<&&Paragraph>| {
        style.contextual_spacing
            && other
                .is_some_and(|o| o.style.style_id.is_some() && o.style.style_id == style.style_id)
    };
    (
        if same(i.checked_sub(1).and_then(|p| paragraphs.get(p))) {
            0.0
        } else {
            style.space_before
        },
        if same(paragraphs.get(i + 1)) {
            0.0
        } else {
            style.space_after
        },
    )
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
        // Paragraphs are measured just ahead of placement, as far as a keep
        // chain reaches, so only that stretch is held in memory.
        let mut window: VecDeque<Measured> = VecDeque::new();
        let mut measured = 0;
        let mut in_chain = false;
        for i in 0..paragraphs.len() {
            // A chain taller than a page isn't kept, so looking past that is moot.
            let page = section.page.height - section.page.top - section.page.bottom;
            while measured <= i
                || (measured < paragraphs.len()
                    && window.back().is_some_and(|m| m.paragraph.style.keep_next)
                    && window.iter().map(Measured::height).sum::<f32>() <= page)
            {
                let (before, after) = spacing(&paragraphs, measured);
                if let Some(paragraph) = paragraphs.get(measured) {
                    window.push_back(measure(
                        fonts,
                        &mut layout,
                        section.page,
                        paragraph,
                        before,
                        after,
                    ));
                }
                measured += 1;
            }
            let chain = window.make_contiguous();
            let Some(m) = chain.first() else { break };
            if m.paragraph.style.page_break_before && !pager.empty {
                pager.new_page(pager.setup, false);
            }
            // Start a new page when what must stay together doesn't fit
            // here but does on a fresh page (where space before is dropped).
            // Only where a chain starts: an unkeepable chain fills pages as usual.
            let kept = (!pager.empty && !in_chain).then(|| kept_height(chain));
            if let Some(kept) = kept.flatten() {
                let page = pager.limit() - pager.setup.top;
                if pager.y + kept > pager.limit() + 0.01 && kept - m.before <= page + 0.01 {
                    pager.new_page(pager.setup, true);
                }
            }
            place_paragraph(&mut pager, fonts, &mut layout.text, m);
            in_chain = m.paragraph.style.keep_next;
            window.pop_front();
        }
    }
    layout.pages = pager.pages;
    layout
}

type GlyphText = BTreeMap<FaceId, BTreeMap<u16, char>>;

/// Note the character a glyph draws, for `ToUnicode`; the first one wins.
fn record(text: &mut GlyphText, face: FaceId, glyph: u16, ch: char) {
    text.entry(face).or_default().entry(glyph).or_insert(ch);
}

fn place_paragraph(pager: &mut Pager, fonts: &Fonts, text: &mut GlyphText, m: &Measured) {
    let style = &m.paragraph.style;
    let (lines, heights) = (&m.lines, &m.heights);
    // Space before is dropped at the top of a page the text flowed onto.
    if !(pager.empty && pager.natural) {
        pager.y += m.before;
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
            emit_line(pager, fonts, text, m, line, top + baseline);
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
    pager.y += m.after;
}

/// Leader characters filling `width`, ending at its right edge.
fn leader_run(
    fonts: &Fonts,
    text: &mut GlyphText,
    item: &Item,
    ch: char,
    x: f32,
    width: f32,
    y: f32,
) -> Option<TextRun> {
    let (face, glyph, found) = fonts.resolve(item.style.face, ch);
    let advance = fonts.get(face)?.advance_pt(glyph, item.size);
    if !found || advance <= 0.0 {
        return None;
    }
    let count = (width / advance).floor();
    if count < 1.0 {
        return None;
    }
    record(text, face, glyph, ch);
    Some(TextRun {
        face,
        size: item.size,
        color: item.style.color,
        x: x + width - count * advance,
        y,
        char_spacing: 0.0,
        glyphs: vec![(glyph, 0.0); count as usize],
    })
}

fn emit_line(
    pager: &mut Pager,
    fonts: &Fonts,
    text: &mut GlyphText,
    m: &Measured,
    line: &Line,
    baseline: f32,
) {
    let style = &m.paragraph.style;
    let setup = pager.setup;
    let first = line.start == 0;
    let indent = style.indent_left + if first { style.first_line } else { 0.0 };
    let avail = setup.width
        - setup.left
        - setup.right
        - style.indent_left
        - style.indent_right
        - if first { style.first_line } else { 0.0 };
    let slack = (avail - line.width).max(0.0);
    let content = m.items.get(line.start..line.content_end).unwrap_or(&[]);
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
        let width = line.ws.get(n).copied().unwrap_or(item.width);
        let hyphen = item.kind == Kind::SoftHyphen && line.hyphen && n + 1 == content.len();
        if item.kind == Kind::Invisible || (item.kind == Kind::SoftHyphen && !hyphen) {
            continue;
        }
        if item.kind == Kind::Tab {
            page.runs.extend(current.take());
            if let Some(&(_, ch)) = line.leaders.iter().find(|&&(i, _)| i == n) {
                let y = baseline - item.rise;
                page.runs
                    .extend(leader_run(fonts, text, item, ch, x, width, y));
            }
            continue;
        }
        let width = if hyphen {
            record(text, item.face, item.glyph, '-');
            item.hyphen
        } else {
            width
        };
        let s = item.style;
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
    use crate::model::{TabAlign, TabStop};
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

    fn tabbed(left: &str, right: &str, tabs: Vec<TabStop>) -> Paragraph {
        Paragraph {
            style: ParagraphStyle {
                tabs,
                ..ParagraphStyle::default()
            },
            inlines: vec![
                Inline::Text(left.into(), body()),
                Inline::Tab(body()),
                Inline::Text(right.into(), body()),
            ],
            mark: body(),
        }
    }

    fn stop(pos: f32, align: TabAlign, leader: Option<char>) -> TabStop {
        TabStop { pos, align, leader }
    }

    #[test]
    fn right_tab_with_dot_leader_ends_text_at_the_stop() {
        let fonts = fonts();
        let p = tabbed(
            "Chapter",
            "12",
            vec![stop(468.0, TabAlign::Right, Some('.'))],
        );
        let laid = layout(&document(vec![p]), &fonts);
        let runs = &laid.pages[0].runs;
        assert_eq!(runs.len(), 3, "text, leader, page number");
        let number = &runs[2];
        assert!((number.x + run_text(&fonts, number) - 540.0).abs() < 0.01);
        let dots = &runs[1];
        assert!(dots.glyphs.len() > 50);
        let dot_end = dots.x + run_text(&fonts, dots);
        assert!(dot_end <= number.x + 0.01 && number.x - dot_end < 3.0);
        assert!(dots.x >= runs[0].x + run_text(&fonts, &runs[0]) - 0.01);
        assert_eq!(laid.text[&dots.face][&dots.glyphs[0].0], '.');
    }

    #[test]
    fn center_and_decimal_tabs() {
        let fonts = fonts();
        let p = tabbed("a", "middle", vec![stop(200.0, TabAlign::Center, None)]);
        let laid = layout(&document(vec![p]), &fonts);
        let word = &laid.pages[0].runs[1];
        let centre = word.x + run_text(&fonts, word) / 2.0;
        assert!((centre - 272.0).abs() < 0.01);

        let p = tabbed("a", "12.50", vec![stop(200.0, TabAlign::Decimal, None)]);
        let laid = layout(&document(vec![p]), &fonts);
        let number = &laid.pages[0].runs[1];
        let font = fonts.get(number.face).unwrap();
        let before_dot: f32 = number.glyphs[..2]
            .iter()
            .map(|&(g, _)| font.advance_pt(g, number.size))
            .sum();
        assert!((number.x + before_dot - 272.0).abs() < 0.01);
    }

    #[test]
    fn default_stops_follow_the_last_custom_stop() {
        let fonts = fonts();
        let mut p = tabbed("a", "b", vec![stop(50.0, TabAlign::Left, None)]);
        p.inlines.insert(2, Inline::Tab(body()));
        let laid = layout(&document(vec![p]), &fonts);
        // 50 pt, then the next multiple of 36 pt after it: 72 pt.
        assert!((laid.pages[0].runs[1].x - (72.0 + 72.0)).abs() < 0.01);
    }

    #[test]
    fn hanging_indent_is_a_stop_unless_a_custom_one_comes_first() {
        let fonts = fonts();
        let hanging = |tabs| {
            let mut p = tabbed("1.", "item", tabs);
            p.style.indent_left = 36.0;
            p.style.first_line = -18.0;
            layout(&document(vec![p]), &fonts).pages[0].runs[1].x
        };
        assert!((hanging(vec![]) - (72.0 + 36.0)).abs() < 0.01);
        let custom = hanging(vec![stop(27.0, TabAlign::Left, None)]);
        assert!((custom - (72.0 + 27.0)).abs() < 0.01);
    }

    #[test]
    fn shows_a_hyphen_where_a_line_breaks_at_a_soft_hyphen() {
        let fonts = fonts();
        let word = format!("{}\u{AD}{}", "a".repeat(60), "b".repeat(60));
        let laid = layout(
            &document(vec![paragraph(&word, ParagraphStyle::default())]),
            &fonts,
        );
        let runs = &laid.pages[0].runs;
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].glyphs.len(), 61);
        let hyphen = runs[0].glyphs[60].0;
        assert_eq!(laid.text[&runs[0].face][&hyphen], '-');
        assert!(runs[0].x + run_text(&fonts, &runs[0]) <= 540.01);

        // Unbroken, the soft hyphen draws nothing.
        let laid = layout(
            &document(vec![paragraph(
                "co\u{AD}operate",
                ParagraphStyle::default(),
            )]),
            &fonts,
        );
        assert_eq!(laid.pages[0].runs[0].glyphs.len(), 9);
    }

    fn filler(n: usize) -> Vec<Paragraph> {
        (0..n)
            .map(|_| paragraph("filler", ParagraphStyle::default()))
            .collect()
    }

    #[test]
    fn keeps_a_heading_with_the_next_paragraph() {
        let mut heading = paragraph("Heading", ParagraphStyle::default());
        heading.style.keep_next = true;
        // The heading fits as the page's last line; the paragraph after doesn't.
        assert_eq!(
            per_page([filler(47), vec![heading.clone(), lines_paragraph(4)]].concat()),
            [47, 5]
        );
        // Without the rule, the heading stays behind.
        let mut free = heading.clone();
        free.style.keep_next = false;
        assert_eq!(
            per_page([filler(47), vec![free, lines_paragraph(4)]].concat()),
            [48, 4]
        );
        // A chain taller than a page is laid out as if unkept.
        let chain: Vec<Paragraph> = (0..60).map(|_| heading.clone()).collect();
        assert_eq!(per_page([filler(10), chain].concat()), [48, 22]);
    }

    #[test]
    fn keeps_lines_together() {
        let mut kept = lines_paragraph(5);
        kept.style.keep_lines = true;
        assert_eq!(per_page([filler(44), vec![kept]].concat()), [44, 5]);
        assert_eq!(
            per_page([filler(44), vec![lines_paragraph(5)]].concat()),
            [47, 2]
        );
    }

    #[test]
    fn keep_with_next_ends_at_a_page_break_and_lets_long_paragraphs_split() {
        let mut heading = paragraph("Heading", ParagraphStyle::default());
        heading.style.keep_next = true;
        let mut broken = lines_paragraph(4);
        broken.style.page_break_before = true;
        // The next paragraph starts a page anyway: the heading stays.
        assert_eq!(
            per_page([filler(47), vec![heading.clone(), broken]].concat()),
            [48, 4]
        );
        // A long paragraph kept with the next may still split.
        let mut long = lines_paragraph(6);
        long.style.keep_next = true;
        assert_eq!(
            per_page([filler(44), vec![long, lines_paragraph(2)]].concat()),
            [48, 4]
        );
    }

    #[test]
    fn a_forced_break_at_a_soft_hyphen_draws_no_hyphen_past_the_margin() {
        let fonts = fonts();
        let a_width = {
            let f = fonts.get(body().face).unwrap();
            f.advance_pt(f.glyph('a').unwrap(), 11.0)
        };
        // Exactly as many letters as fill the line, then a soft hyphen.
        let fill = (468.0 / a_width).floor() as usize;
        let word = format!("{}\u{AD}{}", "a".repeat(fill), "b".repeat(5));
        let laid = layout(
            &document(vec![paragraph(&word, ParagraphStyle::default())]),
            &fonts,
        );
        let first = &laid.pages[0].runs[0];
        assert!(first.x + run_text(&fonts, first) <= 540.01);
    }
}
