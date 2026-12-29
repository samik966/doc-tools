//! Line breaking and pagination.
//!
//! Lines are filled greedily, as Word does: a word goes on the line if it
//! fits, otherwise it starts the next one. Knuth–Plass would choose better
//! breaks, but not Word's. Break opportunities follow Unicode line breaking
//! (UAX #14); spaces at the end of a line hang into the margin.

use crate::font::{FaceId, Font};
use crate::model::{
    collect_paragraphs, Align, Baseline, Block, Document, Field, FieldKind, HFrom, Inline,
    LineSpacing, NumberFormat, Offset, PageSetup, Paragraph, ParagraphStyle, PerPage, Picture,
    Position, RunStyle, Section, SectionStart, TabAlign, TabStop, Table, VFrom, WrapSide,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use table::Grid;
use unicode_linebreak::{linebreaks, BreakOpportunity};

mod table;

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
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    /// Filled rectangles, drawn before the text.
    pub rects: Vec<Rect>,
    pub runs: Vec<TextRun>,
    pub links: Vec<LinkArea>,
    pub images: Vec<PlacedImage>,
}

/// A picture on a page; `y` is its top, from the top of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedImage {
    pub x: f32,
    pub y: f32,
    pub picture: Picture,
    /// Drawn before the fills and text rather than after the fills.
    pub behind: bool,
}

/// A clickable area; `y` is its top, from the top of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Index into the document's links.
    pub link: usize,
}

/// A heading in the document outline.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub page: usize,
    /// Top of the heading's first line, from the top of the page.
    pub y: f32,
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
    pub outline: Vec<OutlineItem>,
    /// Where each anchor's paragraph starts: page index and top.
    pub anchors: Vec<(String, usize, f32)>,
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
    /// Measured with an estimate, drawn with the value where it lands.
    Field(Field),
    /// A picture in the line: see [`Item::picture`].
    Picture,
}

/// What fields show on a page.
#[derive(Debug, Clone, Copy)]
struct FieldValues {
    page: u32,
    format: NumberFormat,
    pages: u32,
    section_pages: u32,
    /// The page is known (a header or footer): a field takes its own width,
    /// not room for a later page's number.
    exact: bool,
}

impl FieldValues {
    fn text(&self, field: Field) -> String {
        let (n, default) = match field.kind {
            FieldKind::Page => (self.page, self.format),
            FieldKind::Pages => (self.pages, NumberFormat::Decimal),
            FieldKind::SectionPages => (self.section_pages, NumberFormat::Decimal),
        };
        field.format.unwrap_or(default).format(n)
    }
}

/// Glyphs drawing `text`: face, glyph, width, and whether a font has it.
fn glyphs(
    fonts: &Fonts,
    style: &RunStyle,
    size: f32,
    text: &str,
    glyph_text: &mut GlyphText,
) -> Vec<(FaceId, u16, f32, bool)> {
    text.chars()
        .map(|ch| {
            let (face, glyph, found) = fonts.resolve(style.face, ch);
            record(glyph_text, face, glyph, ch);
            let width = fonts
                .get(face)
                .map_or(size * 0.5, |f| f.advance_pt(glyph, size))
                + style.char_spacing;
            (face, glyph, width, found)
        })
        .collect()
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
    picture: Option<&'a Picture>,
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
    /// Room the pictures beside it take at its left and right.
    inset: (f32, f32),
    /// Space above it, to clear a picture it can't go beside.
    gap: f32,
}

/// Text narrower than this beside a picture goes below it instead.
const MIN_BESIDE: f32 = 36.0;

/// A picture's box that text flows beside, its distance included: across
/// the text area from its left edge, and down from a paragraph's first
/// line.
#[derive(Debug, Clone, Copy)]
struct Beside {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    side: WrapSide,
}

impl Beside {
    /// The room it takes from a line running from `start` to `end`, at the
    /// left and right; `None` when the side text goes on has none.
    fn room(&self, start: f32, end: f32) -> Option<(f32, f32)> {
        if self.right <= start || self.left >= end {
            return Some((0.0, 0.0));
        }
        let (before, after) = (self.left - start, end - self.right);
        let side = match self.side {
            WrapSide::Wider if before > after => WrapSide::Left,
            WrapSide::Wider => WrapSide::Right,
            side => side,
        };
        match side {
            WrapSide::Left => (before > 0.0).then_some((0.0, end - self.left)),
            _ => (after > 0.0).then_some((self.right - start, 0.0)),
        }
    }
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

/// A picture outside the text flow, drawn with the line holding item `at`.
type Floating<'a> = (usize, &'a Picture, &'a Position, Option<usize>);

/// A footnote referred to from item `at`: (item, footnote).
type NoteRef = (usize, usize);

/// Measure a paragraph's characters and find its break opportunities; also
/// the paragraph's floating pictures and footnote references.
fn items<'a>(
    fonts: &Fonts,
    paragraph: &'a Paragraph,
    layout: &mut Layout,
    values: FieldValues,
) -> (Vec<Item<'a>>, Vec<Floating<'a>>, Vec<NoteRef>) {
    let mut items = Vec::new();
    let mut floats = Vec::new();
    let mut notes = Vec::new();
    let mut text = String::new();
    for inline in &paragraph.inlines {
        let (kind_text, style): (&str, &RunStyle) = match inline {
            Inline::Text(t, s) => (t, s),
            Inline::Note(note, mark, s) => {
                notes.push((items.len(), *note));
                (mark, s)
            }
            Inline::Tab(s) => ("\t", s),
            Inline::LineBreak => ("\n", &paragraph.mark),
            Inline::PageBreak => ("\n", &paragraph.mark),
            // One item, breaking like a digit.
            Inline::Field(_, s) => ("0", s),
            // Breaks are allowed on both sides (UAX #14 class CB).
            Inline::Picture(_, s) => ("\u{FFFC}", s),
            Inline::Float(picture, position, link) => {
                floats.push((items.len(), picture, position, *link));
                continue;
            }
        };
        let picture = match inline {
            Inline::Picture(picture, _) => Some(picture),
            _ => None,
        };
        let (size, rise) = match style.baseline {
            _ if picture.is_some() => (style.size, 0.0),
            Baseline::Normal => (style.size, 0.0),
            Baseline::Superscript => (style.size * SCRIPT_SIZE, style.size * SUPER_RISE),
            Baseline::Subscript => (style.size * SCRIPT_SIZE, style.size * SUB_RISE),
        };
        for ch in kind_text.chars() {
            let kind = match (inline, ch) {
                (Inline::Tab(_), _) => Kind::Tab,
                (Inline::LineBreak, _) => Kind::LineBreak,
                (Inline::PageBreak, _) => Kind::PageBreak,
                (Inline::Field(field, _), _) => Kind::Field(*field),
                (Inline::Picture(..), _) => Kind::Picture,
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
                Kind::Field(field) => {
                    // The paragraph may land on a later page than it is
                    // measured on: room for the next number and the last.
                    let mut width = 0.0f32;
                    let candidates = [values.page, values.page.saturating_add(1), values.pages];
                    let count = if values.exact { 1 } else { candidates.len() };
                    for (n, page) in candidates.into_iter().take(count).enumerate() {
                        let text = FieldValues { page, ..values }.text(field);
                        let drawn = glyphs(fonts, style, size, &text, &mut layout.text);
                        if n == 0 {
                            layout.missing += drawn.iter().filter(|g| !g.3).count();
                        }
                        width = width.max(drawn.iter().map(|g| g.2).sum());
                    }
                    (style.face, 0, width, 0.0)
                }
                Kind::Picture => (style.face, 0, picture.map_or(0.0, |p| p.width), 0.0),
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
                picture,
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
    (items, floats, notes)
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

/// The line of items from `start`, `width` wide from `left`. Beside a
/// picture (`narrow`), a tab stop past the room left becomes a right stop at
/// its end, as at the right margin.
fn one_line(
    items: &[Item],
    frame: &Frame,
    start: usize,
    first: bool,
    (width, left): (f32, f32),
    narrow: bool,
) -> Line {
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
            let mut stop = frame.stop(pos, first);
            if narrow && stop.pos > left + width + 0.01 {
                stop.pos = left + width;
                stop.align = TabAlign::Right;
            }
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
        && items
            .get(content_end - 1)
            .is_some_and(|it| matches!(it.kind, Kind::Space | Kind::LineBreak | Kind::PageBreak))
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
    Line {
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
        inset: (0.0, 0.0),
        gap: 0.0,
    }
}

/// Whether `line` ends inside a word, cut where no break is allowed.
fn cut(items: &[Item], line: &Line) -> bool {
    items
        .get(line.end)
        .is_some_and(|it| !it.allowed && !it.mandatory)
        && line.end > line.start
        && !items
            .get(line.end - 1)
            .is_some_and(|it| matches!(it.kind, Kind::LineBreak | Kind::PageBreak))
}

/// Break items into lines within `frame`, beside the pictures in `beside`
/// (from the first line's top); `height` measures a line.
fn break_lines(
    items: &[Item],
    frame: &Frame,
    mut beside: &[Beside],
    paged: bool,
    height: impl Fn(&Line) -> f32,
) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut start = 0;
    let mut y = 0.0;
    while start < items.len() || lines.is_empty() {
        let first = lines.is_empty();
        let slot = usize::from(!first);
        let (width, left) = (
            frame.avail.get(slot).copied().unwrap_or(0.0),
            frame.origin.get(slot).copied().unwrap_or(0.0),
        );
        let mut line = one_line(items, frame, start, first, (width, left), false);
        // A line beside a picture is broken again in the room left; with
        // too little room, it moves below the picture.
        let mut gap = 0.0f32;
        for _ in 0..=beside.len() {
            let h = height(&line);
            let near = || {
                beside
                    .iter()
                    .filter(move |b| b.top < y + gap + h && y + gap < b.bottom)
            };
            let mut inset = (0.0f32, 0.0f32);
            let mut blocked = false;
            for cut in near().map(|b| b.room(left, left + width)) {
                match cut {
                    Some(cut) => inset = (inset.0.max(cut.0), inset.1.max(cut.1)),
                    None => blocked = true,
                }
            }
            // Broken again in the room left, unless a word is wider than it
            // (cut where no break is allowed, which a full line didn't need).
            let room = (width - inset.0 - inset.1, left + inset.0);
            let narrow = room.0 >= MIN_BESIDE.min(width) && inset != (0.0, 0.0);
            let narrowed =
                (narrow && !blocked).then(|| one_line(items, frame, start, first, room, true));
            if blocked
                || room.0 < MIN_BESIDE.min(width)
                || narrowed
                    .as_ref()
                    .is_some_and(|n| n.width > room.0 + 0.01 || cut(items, n) && !cut(items, &line))
            {
                // Below the pictures beside it; checked again there.
                let clear = near().map(|b| b.bottom - y).fold(gap, f32::max);
                gap = clear;
                continue;
            }
            if let Some(narrowed) = narrowed {
                line = Line { inset, ..narrowed };
            }
            break;
        }
        line.gap = gap;
        y += gap + height(&line);
        let end = line.end;
        // The pictures stay on the page a page break leaves.
        if line.page_break && paged {
            beside = &[];
        }
        lines.push(line);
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
            inset: (0.0, 0.0),
            gap: 0.0,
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
    let line_items = items.get(line.start..line.end).unwrap_or(&[]);
    let styles = line_items.iter().map(|it| it.style).chain(mark);
    for style in styles {
        let (a, d) = metrics(fonts, style);
        ascent = ascent.max(a);
        descent = descent.max(d);
    }
    for picture in line_items.iter().filter_map(|it| it.picture) {
        ascent = ascent.max(picture.height);
    }
    let natural = ascent + descent;
    let height = match spacing {
        LineSpacing::Multiple(m) => natural * m,
        LineSpacing::Exact(h) => h,
        LineSpacing::AtLeast(h) => natural.max(h),
    };
    (height, height - descent)
}

/// A page's place in the document.
#[derive(Debug, Clone, Copy)]
struct PageInfo {
    section: usize,
    number: u32,
    format: NumberFormat,
    /// The section's first page.
    first: bool,
}

/// Heights of a section's headers or footers.
type Heights = PerPage<f32>;

/// Page counts from an earlier pass, for fields in the body.
#[derive(Debug, Clone, Default, PartialEq)]
struct Totals {
    pages: u32,
    section_pages: Vec<u32>,
    /// Header and footer heights of the pages that need more than the
    /// section's estimate (else 0), by section, page number and whether
    /// the page is the section's first.
    taller: HashMap<(usize, u32, bool), [f32; 2]>,
    /// Each section's last page number.
    last: Vec<u32>,
}

struct Pager {
    pages: Vec<Page>,
    info: Vec<PageInfo>,
    setup: PageSetup,
    /// The current page's body area, top to bottom.
    top: f32,
    bottom: f32,
    y: f32,
    /// Nothing placed on the current page yet.
    empty: bool,
    /// The current page started because the previous one was full.
    natural: bool,
    section: usize,
    format: NumberFormat,
    headers: Heights,
    footers: Heights,
    /// The next page's number, where a section restarts numbering.
    restart: Option<u32>,
    /// The next page is its section's first.
    section_first: bool,
    totals: Option<Rc<Totals>>,
    /// Footnotes' line heights, by footnote: what fits where.
    shapes: Vec<Shape>,
    /// Footnotes referred to from lines drawn, not yet given room.
    pending: Vec<usize>,
    /// Footnotes waiting for room at the foot of a page, and where each
    /// continues from.
    waiting: Vec<(usize, Cursor)>,
    /// Each page's footnotes.
    notes: Vec<PageNotes>,
    /// Height of the last body line: room kept for the body on a page that
    /// notes continued from the page before would fill.
    line: f32,
}

/// Height of the line above a page's footnotes.
const SEPARATOR: f32 = 12.0;

/// The heights in a footnote: of each paragraph, the space before, its
/// lines and the space after; a table is one line.
type Shape = Vec<(f32, Vec<f32>, f32)>;

fn shape(pieces: &[Piece]) -> Shape {
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Paragraph(m) => (
                m.before,
                m.heights.iter().map(|&(h, _)| h).collect(),
                m.after,
            ),
            Piece::Table(grid) => (0.0, vec![grid.height()], 0.0),
        })
        .collect()
}

/// How much of `shape` from `from` fits in `room`: where it stops and the
/// height. With `force`, the first line goes in whatever its height, so that
/// a note taller than any page still moves on.
fn fit(shape: &Shape, from: Cursor, room: f32, force: bool) -> (Cursor, f32) {
    let mut at = from;
    let mut y = 0.0;
    'pieces: while let Some((before, lines, after)) = shape.get(at.piece) {
        if at.line == 0 {
            y += before;
        }
        while let Some(&h) = lines.get(at.line) {
            if !(force && at == from) && y + h > room + 0.01 {
                break 'pieces;
            }
            y += h;
            at.line += 1;
        }
        y += after;
        at = Cursor {
            piece: at.piece + 1,
            line: 0,
        };
    }
    (at, y)
}

/// A page's footnotes, drawn at the foot of its body area.
#[derive(Debug, Clone, Default)]
struct PageNotes {
    /// The body area's bottom, and the height the notes take above it.
    bottom: f32,
    height: f32,
    /// The first continues a note from the page before.
    continued: bool,
    /// Parts of footnotes: the note, from and to where, and the height.
    parts: Vec<(usize, Cursor, Cursor, f32)>,
}

impl Pager {
    fn new(setup: PageSetup, totals: Option<Rc<Totals>>) -> Pager {
        Pager {
            pages: Vec::new(),
            info: Vec::new(),
            setup,
            top: setup.top,
            bottom: setup.height - setup.bottom,
            y: setup.top,
            empty: true,
            natural: false,
            section: 0,
            format: NumberFormat::Decimal,
            headers: Heights::default(),
            footers: Heights::default(),
            restart: None,
            section_first: true,
            totals,
            shapes: Vec::new(),
            pending: Vec::new(),
            waiting: Vec::new(),
            notes: Vec::new(),
            line: SEPARATOR,
        }
    }

    /// Pages from here on belong to section `index`.
    fn begin_section(&mut self, index: usize, section: &Section, heights: [Heights; 2]) {
        self.section = index;
        self.setup = section.page;
        self.format = section.numbering.format;
        [self.headers, self.footers] = heights;
        self.restart = section.numbering.start;
        self.section_first = true;
    }

    fn number(&self) -> u32 {
        self.info.last().map_or(0, |i| i.number)
    }

    fn next_number(&self) -> u32 {
        self.restart.unwrap_or(self.number().saturating_add(1))
    }

    /// Start section `index`: on the current page when it is continuous or
    /// the page is still empty, else on a new page, after a blank one when
    /// an odd- or even-page start needs it.
    fn start_section(&mut self, index: usize, section: &Section, heights: [Heights; 2]) {
        if self.pages.is_empty() {
            self.begin_section(index, section, heights);
            self.new_page(false);
            return;
        }
        let same_size =
            section.page.width == self.setup.width && section.page.height == self.setup.height;
        if section.start == SectionStart::Continuous && same_size && !self.empty {
            // The page keeps its header, footer and number; a restart
            // applies from the next page.
            self.begin_section(index, section, heights);
            self.section_first = false;
            return;
        }
        let here = if self.empty {
            self.number()
        } else {
            self.number().saturating_add(1)
        };
        let next = section.numbering.start.unwrap_or(here);
        let blank = match section.start {
            SectionStart::OddPage => next % 2 == 0,
            SectionStart::EvenPage => next % 2 == 1,
            _ => false,
        };
        // A blank page belongs to the previous section: an empty current
        // page becomes it, or one is added.
        if blank && !self.empty {
            self.new_page(false);
        }
        self.begin_section(index, section, heights);
        // A page holding notes continued from the old section stays its.
        if self.empty && !blank && self.notes_fresh() {
            self.adopt();
        } else {
            self.new_page(false);
        }
    }

    fn new_page(&mut self, natural: bool) {
        let setup = self.setup;
        self.pages.push(Page {
            width: setup.width,
            height: setup.height,
            rects: Vec::new(),
            runs: Vec::new(),
            links: Vec::new(),
            images: Vec::new(),
        });
        self.info.push(PageInfo {
            section: self.section,
            number: self.next_number(),
            format: self.format,
            first: std::mem::take(&mut self.section_first),
        });
        self.restart = None;
        self.notes.push(PageNotes::default());
        self.frame();
        self.empty = true;
        self.natural = natural;
        self.continue_notes();
    }

    /// Notes that didn't fit on the page before continue on this one,
    /// leaving room for a line of the body.
    fn continue_notes(&mut self) {
        self.place_notes(self.top + self.line, true);
    }

    /// Give room at the foot of the page to the notes referred to from lines
    /// drawn so far, the body now reaching down to `y`; what doesn't fit
    /// waits for the next page.
    fn commit_notes(&mut self, y: f32) {
        for note in std::mem::take(&mut self.pending) {
            self.waiting.push((note, Cursor::default()));
        }
        self.place_notes(y, false);
    }

    /// Place waiting notes at the foot of the page, the body reaching down
    /// to `y`. With `force`, the first goes in even if too tall.
    fn place_notes(&mut self, y: f32, force: bool) {
        let Some(page) = self.notes.last_mut() else {
            return;
        };
        // Few notes wait at once: the front is taken off by shifting.
        while let Some(&(note, from)) = self.waiting.first() {
            let Some(shape) = self.shapes.get(note).filter(|s| from.piece < s.len()) else {
                self.waiting.remove(0); // empty, or done
                continue;
            };
            let separator = if page.parts.is_empty() {
                SEPARATOR
            } else {
                0.0
            };
            let room = page.bottom - page.height - y - separator;
            let (to, height) = fit(shape, from, room, force && page.parts.is_empty());
            if to == from {
                break;
            }
            if page.parts.is_empty() {
                page.continued = from != Cursor::default();
            }
            page.height += separator + height;
            page.parts.push((note, from, to, height));
            if to.piece < shape.len() {
                if let Some(front) = self.waiting.first_mut() {
                    front.1 = to;
                }
                break;
            }
            self.waiting.remove(0);
        }
    }

    /// What a line referring to `notes` needs below it to start them on
    /// this page, and what they take once placed, at most.
    fn note_room(&self, mut notes: impl Iterator<Item = usize>, fresh: bool) -> (f32, f32) {
        let Some(first) = notes.next() else {
            return (0.0, 0.0);
        };
        if !self.waiting.is_empty() {
            return (0.0, 0.0); // they wait for the next page anyway
        }
        let separator = if fresh { SEPARATOR } else { 0.0 };
        let total = |n: usize| {
            self.shapes.get(n).map_or(0.0, |s| {
                s.iter()
                    .map(|(b, lines, a)| b + lines.iter().sum::<f32>() + a)
                    .sum()
            })
        };
        let start = self
            .shapes
            .get(first)
            .and_then(|s| s.first())
            .map_or(0.0, |(b, lines, _)| {
                b + lines.first().copied().unwrap_or(0.0)
            });
        (
            separator + start,
            separator + total(first) + notes.map(total).sum::<f32>(),
        )
    }

    /// No notes placed on the current page yet.
    fn notes_fresh(&self) -> bool {
        self.notes.last().is_none_or(|n| n.parts.is_empty())
    }

    /// Give the current, still empty page to the section begun last.
    fn adopt(&mut self) {
        let number = self.restart.take().unwrap_or(self.number());
        let first = std::mem::take(&mut self.section_first);
        if let Some(info) = self.info.last_mut() {
            *info = PageInfo {
                section: self.section,
                number,
                format: self.format,
                first,
            };
        }
        let setup = self.setup;
        if let Some(page) = self.pages.last_mut() {
            (page.width, page.height) = (setup.width, setup.height);
        }
        self.frame();
    }

    /// Set the body area of the current page: the margins, pushed in by a
    /// header or footer that reaches past them.
    fn frame(&mut self) {
        let (first, number) = self.info.last().map_or((true, 1), |i| (i.first, i.number));
        let page = (self.section, number, first);
        let [header, footer] = self.totals.as_ref().map_or([0.0; 2], |t| {
            // A page past the section's last one so far (text that room
            // pushed on) is taken to need what that last page needed, the
            // section's first or not; the next pass measures it.
            let last = t.last.get(self.section).copied().unwrap_or(0);
            let at_last = |first| t.taller.get(&(self.section, last, first));
            t.taller
                .get(&page)
                .or_else(|| {
                    (number > last)
                        .then(|| at_last(false).or(at_last(true)))
                        .flatten()
                })
                .copied()
                .unwrap_or([0.0; 2])
        });
        let s = self.setup;
        self.top = if s.top_fixed {
            s.top
        } else {
            s.top
                .max(s.header + self.headers.for_page(first, number).max(header))
        };
        self.bottom = if s.bottom_fixed {
            s.height - s.bottom
        } else {
            (s.height - s.bottom)
                .min(s.height - s.footer - self.footers.for_page(first, number).max(footer))
        };
        self.y = self.top;
        if let Some(notes) = self.notes.last_mut() {
            notes.bottom = self.bottom;
        }
    }

    /// The bottom of the body text: above the page's footnotes.
    fn limit(&self) -> f32 {
        self.bottom - self.notes.last().map_or(0.0, |n| n.height)
    }

    fn page(&mut self) -> Option<&mut Page> {
        self.pages.last_mut()
    }

    /// Field values on the current page: totals from an earlier pass, or
    /// the counts so far.
    fn values(&self) -> FieldValues {
        // The page's own section: after a continuous break, the earlier one.
        let (section, format) = self
            .info
            .last()
            .map_or((self.section, self.format), |i| (i.section, i.format));
        let so_far = || {
            let pages = self.info.iter().filter(|i| i.section == section).count();
            u32::try_from(pages).unwrap_or(u32::MAX)
        };
        FieldValues {
            page: self.number(),
            format,
            pages: self.totals.as_ref().map_or_else(
                || u32::try_from(self.pages.len()).unwrap_or(u32::MAX),
                |t| t.pages,
            ),
            section_pages: self
                .totals
                .as_ref()
                .and_then(|t| t.section_pages.get(section).copied())
                .unwrap_or_else(so_far),
            exact: false,
        }
    }
}

/// A paragraph broken into lines, ready to place.
struct Measured<'a> {
    paragraph: &'a Paragraph,
    items: Vec<Item<'a>>,
    floats: Vec<Floating<'a>>,
    notes: Vec<NoteRef>,
    lines: Vec<Line>,
    /// Height and baseline of each line.
    heights: Vec<(f32, f32)>,
    /// What stays on the first line's page, from its top: the pictures
    /// text flows beside, and the lines beside them; 0 without such a
    /// picture.
    bound: f32,
    /// The lines beside those pictures, from the first.
    /// The bottom of the lowest of those pictures, from the first line's top.
    tall: f32,
    beside_lines: usize,
    before: f32,
    /// The space after it, clearing its pictures.
    after: f32,
    /// The space after it as asked: where it ends on a page after its
    /// pictures'.
    space_after: f32,
}

impl Measured<'_> {
    fn height(&self) -> f32 {
        self.before + self.heights.iter().map(|&(h, _)| h).sum::<f32>() + self.after
    }

    /// The footnotes referred to from `line`.
    fn notes_in<'l>(&'l self, line: &'l Line) -> impl Iterator<Item = usize> + 'l {
        self.notes
            .iter()
            .filter(|&&(at, _)| line.start <= at && (at < line.end || line.last))
            .map(|&(_, note)| note)
    }
}

/// Measure a paragraph, its lines beside the pictures in it that text flows
/// beside.
/// `paged`: laid out in the body, where page breaks start a page.
fn measure<'a>(
    fonts: &Fonts,
    layout: &mut Layout,
    setup: PageSetup,
    paragraph: &'a Paragraph,
    (before, mut after): (f32, f32),
    values: FieldValues,
    paged: bool,
) -> Measured<'a> {
    let style = &paragraph.style;
    let (items, floats, notes) = items(fonts, paragraph, layout, values);
    let base = setup.width - setup.left - setup.right - style.indent_left - style.indent_right;
    let mut beside = Vec::new();
    let mut tall = 0.0f32;
    for &(_, picture, position, _) in &floats {
        let Some(wrap) = position.wrap.filter(|_| beside_text(position)) else {
            continue;
        };
        let (left, width) = across(setup, position.x_from);
        let x = offset(position.x, left, width, picture.width) - setup.left;
        let y = beside_top(setup, picture, position);
        tall = tall.max(y + picture.height);
        let (left, right) = (x - wrap.dist.left, x + picture.width + wrap.dist.right);
        // One clear of the text, in a margin, takes no room.
        let start = style.indent_left + style.first_line.min(0.0);
        if right <= start || left >= style.indent_left + base {
            continue;
        }
        beside.push(Beside {
            left,
            right,
            top: y - wrap.dist.top,
            bottom: y + picture.height + wrap.dist.bottom,
            side: wrap.side,
        });
    }
    let height = |line: &Line| {
        let mark = (line.end >= items.len()).then_some(&paragraph.mark);
        line_height(fonts, &items, line, mark, style.line).0
    };
    let lines = break_lines(
        &items,
        &Frame {
            avail: [base - style.first_line, base],
            origin: [style.indent_left + style.first_line, style.indent_left],
            indent_left: style.indent_left,
            tabs: &style.tabs,
            tab_stop: setup.tab_stop,
        },
        &beside,
        paged,
        height,
    );
    let heights: Vec<(f32, f32)> = lines
        .iter()
        .map(|line| {
            let (h, b) = line_height(
                fonts,
                &items,
                line,
                line.last.then_some(&paragraph.mark),
                style.line,
            );
            (h + line.gap, b + line.gap)
        })
        .collect();
    // The pictures and the lines beside them stay on one page; what follows
    // the paragraph starts below them.
    // A page break ends what stays with them.
    let page = lines
        .iter()
        .position(|l| l.page_break && paged)
        .map_or(lines.len(), |n| n + 1);
    let beside_lines = lines
        .get(..page)
        .unwrap_or(&[])
        .iter()
        .rposition(|l| l.inset != (0.0, 0.0) || l.gap > 0.0)
        .map_or(0, |n| n + 1);
    let bound = heights
        .iter()
        .take(beside_lines)
        .map(|&(h, _)| h)
        .sum::<f32>()
        .max(tall);
    let text = heights.iter().map(|&(h, _)| h).sum::<f32>();
    let bottom = beside.iter().map(|b| b.bottom).fold(0.0, f32::max);
    let space_after = after;
    // Where page breaks are kept, the pictures stay on the page before.
    if page == lines.len() {
        after = after.max(bottom - text);
    }
    Measured {
        paragraph,
        items,
        floats,
        notes,
        lines,
        heights,
        bound,
        tall,
        beside_lines,
        before,
        after,
        space_after,
    }
}

/// How far below its paragraph's top a picture text flows beside goes:
/// as placed, but within a page's text area.
fn beside_top(setup: PageSetup, picture: &Picture, position: &Position) -> f32 {
    let body = setup.height - setup.top - setup.bottom;
    let y = offset(position.y, 0.0, 0.0, picture.height);
    y.min(body - picture.height).max(0.0)
}

/// Whether text flows beside a picture placed at `position`.
fn beside_text(position: &Position) -> bool {
    position.y_from == VFrom::Paragraph && position.wrap.is_some()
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
        let lines = m.heights.iter().take(count).map(|&(h, _)| h).sum::<f32>();
        height += m.before + lines;
        if !more || broken {
            // Its pictures go with its first line; a space after counted
            // below clears them.
            height = height.max(height - lines + m.bound);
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
    let (mut laid, mut info, mut notes, mut pieces) = pass(document, fonts, None);
    // Page counts in the body are known only once it is laid out: once more.
    let mut body = Vec::new();
    for section in &document.sections {
        collect_paragraphs(&section.blocks, &mut body);
    }
    let counts = body.iter().any(|p| {
        p.inlines
            .iter()
            .any(|i| matches!(i, Inline::Field(f, _) if f.kind != FieldKind::Page))
    });
    // Until the counts settle: rarely more than once, as a count's width
    // seldom moves a page break.
    // Headers and footers taller on some pages than at page 1 (a page
    // number in words) also take another pass, with room on those pages.
    let mut totals = totals(document, fonts, &info);
    let again = counts || !totals.taller.is_empty();
    for _ in 0..if again { 3 } else { 0 } {
        (laid, info, notes, pieces) = pass(document, fonts, Some(Rc::new(totals.clone())));
        let mut again = self::totals(document, fonts, &info);
        // Room once given stays, so that the passes settle: a page given
        // room can push text onto new pages that need it too.
        for (&page, &[header, footer]) in &totals.taller {
            let room = again.taller.entry(page).or_default();
            *room = [room[0].max(header), room[1].max(footer)];
        }
        if again == totals {
            break;
        }
        totals = again;
    }
    // Headers, footers and footnotes last, with the final counts.
    let totals = Rc::new(totals);
    for (index, page) in info.iter().enumerate() {
        let notes = notes.get(index).map(|n| (n, &pieces[..]));
        draw_margins(document, fonts, &mut laid, index, *page, &totals, notes);
    }
    laid
}

/// Page counts of the document and of each section.
fn totals(document: &Document, fonts: &Fonts, info: &[PageInfo]) -> Totals {
    let mut section_pages = vec![0u32; document.sections.len()];
    let mut last = vec![0u32; document.sections.len()];
    for page in info {
        if let Some(n) = section_pages.get_mut(page.section) {
            *n += 1;
        }
        if let Some(n) = last.get_mut(page.section) {
            *n = page.number;
        }
    }
    let mut totals = Totals {
        pages: u32::try_from(info.len()).unwrap_or(u32::MAX),
        section_pages,
        taller: HashMap::new(),
        last,
    };
    totals.taller = taller(document, fonts, info, &totals);
    totals
}

/// Consecutive paragraphs, or a table.
enum Stretch<'a> {
    Paragraphs(Vec<&'a Paragraph>),
    Table(&'a Table),
}

/// `blocks` as stretches of paragraphs between tables: contextual spacing and
/// keep chains work within a run.
fn stretches(blocks: &[Block]) -> Vec<Stretch<'_>> {
    let mut out = Vec::new();
    for block in blocks {
        match (block, out.last_mut()) {
            (Block::Paragraph(p), Some(Stretch::Paragraphs(ps))) => ps.push(p),
            (Block::Paragraph(p), _) => out.push(Stretch::Paragraphs(vec![p])),
            (Block::Table(t), _) => out.push(Stretch::Table(t)),
        }
    }
    out
}

/// Measured content laid out without page breaks: a cell's, a header's.
enum Piece<'a> {
    Paragraph(Measured<'a>),
    Table(Grid<'a>),
}

impl Piece<'_> {
    fn height(&self) -> f32 {
        match self {
            Piece::Paragraph(m) => m.height(),
            Piece::Table(grid) => grid.height(),
        }
    }

    /// Height of what must fit for the piece to start: a paragraph's first
    /// line with the space before it, a table's first rows.
    fn first_line(&self) -> f32 {
        match self {
            // With the pictures that go with it.
            Piece::Paragraph(m) => {
                m.before + m.heights.first().map_or(0.0, |&(h, _)| h).max(m.bound)
            }
            Piece::Table(grid) => grid.first_rows(),
        }
    }
}

/// Measure blocks laid out one after another in the text area of `setup`.
fn measure_blocks<'a>(
    fonts: &Fonts,
    layout: &mut Layout,
    setup: PageSetup,
    blocks: &'a [Block],
    values: FieldValues,
) -> Vec<Piece<'a>> {
    let mut pieces = Vec::new();
    for stretch in stretches(blocks) {
        match stretch {
            Stretch::Paragraphs(ps) => {
                for (i, p) in ps.iter().enumerate() {
                    let m = measure(fonts, layout, setup, p, spacing(&ps, i), values, false);
                    pieces.push(Piece::Paragraph(m));
                }
            }
            Stretch::Table(t) => {
                pieces.push(Piece::Table(Grid::measure(fonts, layout, setup, t, values)))
            }
        }
    }
    pieces
}

/// Where drawing of pieces stopped: the piece and its next line.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Cursor {
    piece: usize,
    line: usize,
}

/// Draw `pieces` from `from`, the first at `top`, in the text area of
/// `setup`, up to `to` or as far as fits above `limit`; at least one line
/// or table, so that drawing moves on. Returns where it stopped and the
/// height used.
/// Page breaks inside are ignored. With `marks`, headings and anchors are
/// recorded for the outline and links.
fn draw_flow(
    pager: &mut Pager,
    fonts: &Fonts,
    layout: &mut Layout,
    pieces: &[Piece],
    setup: PageSetup,
    (from, to, top, limit, paged): (Cursor, Option<Cursor>, f32, f32, bool),
    marks: bool,
) -> (Cursor, f32) {
    let saved = std::mem::replace(&mut pager.setup, setup);
    let mut at = from;
    let mut y = top;
    let mut drawn = false;
    'pieces: while let Some(piece) = pieces.get(at.piece) {
        if Some(at) == to {
            break;
        }
        match piece {
            Piece::Paragraph(m) => {
                // Its pictures and the lines beside them go on one page.
                // (Where the rest goes on the next page.)
                if paged && at.line == 0 && drawn && y + m.before + m.bound > limit + 0.01 {
                    break;
                }
                if at.line == 0 {
                    y += m.before;
                }
                // The paragraph's top on this page; continued from the
                // page before, it has its pictures there.
                let (top, continued) = (y, at.line > 0);
                while let (Some(line), Some(&(height, baseline))) =
                    (m.lines.get(at.line), m.heights.get(at.line))
                {
                    let (line, height, baseline) = away(line, (height, baseline), continued);
                    if drawn && y + height > limit + 0.01 || Some(at) == to {
                        break 'pieces;
                    }
                    if at.line == 0 && marks {
                        mark(layout, m.paragraph, pager.pages.len().saturating_sub(1), y);
                    }
                    emit_line(
                        pager,
                        fonts,
                        &mut layout.text,
                        m,
                        &line,
                        (y + baseline, top),
                    );
                    y += height;
                    at.line += 1;
                    drawn = true;
                }
                y += if continued { m.space_after } else { m.after };
            }
            Piece::Table(grid) => {
                let height = grid.height();
                if drawn && y + height > limit + 0.01 {
                    break;
                }
                grid.draw(pager, fonts, layout, y, marks);
                y += height;
                drawn = true;
            }
        }
        at = Cursor {
            piece: at.piece + 1,
            line: 0,
        };
    }
    pager.setup = saved;
    (at, y - top)
}

/// Heights of a section's headers and footers, with fields estimated.
fn margin_heights(fonts: &Fonts, layout: &mut Layout, section: &Section) -> [Heights; 2] {
    let values = FieldValues {
        page: 1,
        format: section.numbering.format,
        pages: 1,
        section_pages: 1,
        exact: true,
    };
    let mut height = |blocks: &[Block]| {
        measure_blocks(fonts, layout, section.page, blocks, values)
            .iter()
            .map(Piece::height)
            .sum::<f32>()
    };
    [
        section.headers.map(|b| height(b)),
        section.footers.map(|b| height(b)),
    ]
}

/// Pages whose header or footer, measured with the page's own number and
/// the counts, is taller than at page 1 (a number in words, a long count):
/// by section, page number and whether it is the section's first page.
fn taller(
    document: &Document,
    fonts: &Fonts,
    info: &[PageInfo],
    totals: &Totals,
) -> HashMap<(usize, u32, bool), [f32; 2]> {
    let mut layout = Layout::default();
    let estimates: Vec<[Heights; 2]> = document
        .sections
        .iter()
        .map(|section| margin_heights(fonts, &mut layout, section))
        .collect();
    let mut taller = HashMap::new();
    for page in info {
        let (Some(section), Some(estimate)) = (
            document.sections.get(page.section),
            estimates.get(page.section),
        ) else {
            continue;
        };
        let values = FieldValues {
            page: page.number,
            format: page.format,
            pages: totals.pages,
            section_pages: totals.section_pages.get(page.section).copied().unwrap_or(1),
            exact: true,
        };
        let mut heights = [0.0f32; 2];
        for ((margins, estimate), height) in [&section.headers, &section.footers]
            .into_iter()
            .zip(estimate)
            .zip(&mut heights)
        {
            let blocks = margins.for_page(page.first, page.number);
            if fields_in(blocks) {
                let pieces = measure_blocks(fonts, &mut layout, section.page, blocks, values);
                let measured: f32 = pieces.iter().map(Piece::height).sum();
                if measured > *estimate.for_page(page.first, page.number) {
                    *height = measured;
                }
            }
        }
        if heights != [0.0; 2] {
            taller.insert((page.section, page.number, page.first), heights);
        }
    }
    taller
}

/// Whether `blocks` hold a field, whose text changes from page to page.
fn fields_in(blocks: &[Block]) -> bool {
    let mut paragraphs = Vec::new();
    collect_paragraphs(blocks, &mut paragraphs);
    paragraphs
        .iter()
        .any(|p| p.inlines.iter().any(|i| matches!(i, Inline::Field(..))))
}

/// Footnotes measured in the text area of `setup`, with fields estimated.
fn measure_notes<'a>(
    fonts: &Fonts,
    layout: &mut Layout,
    setup: PageSetup,
    document: &'a Document,
) -> Vec<Vec<Piece<'a>>> {
    let values = FieldValues {
        page: 1,
        format: NumberFormat::Decimal,
        pages: 1,
        section_pages: 1,
        exact: false,
    };
    document
        .footnotes
        .iter()
        .map(|blocks| measure_blocks(fonts, layout, setup, blocks, values))
        .collect()
}

/// One layout of the body; field counts in it come from `totals`. Returns
/// the layout without headers, footers and footnotes, where each page
/// belongs, the footnotes each page holds, and the footnotes measured.
fn pass<'a>(
    document: &'a Document,
    fonts: &Fonts,
    totals: Option<Rc<Totals>>,
) -> (Layout, Vec<PageInfo>, Vec<PageNotes>, Vec<Vec<Piece<'a>>>) {
    let mut layout = Layout::default();
    let first = document
        .sections
        .first()
        .map(|s| s.page)
        .unwrap_or_default();
    let mut pager = Pager::new(first, totals);
    let pieces = measure_notes(fonts, &mut layout, first, document);
    pager.shapes = pieces.iter().map(|p| shape(p)).collect();
    for (index, section) in document.sections.iter().enumerate() {
        let heights = margin_heights(fonts, &mut layout, section);
        pager.start_section(index, section, heights);
        place_blocks(
            &mut pager,
            fonts,
            &mut layout,
            section.page,
            &section.blocks,
        );
    }
    // Endnotes after the last section, below a separator line.
    if let (false, Some(last)) = (document.endnotes.is_empty(), document.sections.last()) {
        if pager.y + SEPARATOR > pager.limit() {
            pager.new_page(true);
        }
        let (x, y) = (pager.setup.left, pager.y + SEPARATOR / 2.0);
        if let Some(page) = pager.page() {
            page.rects.push(separator(x, y, 144.0));
        }
        pager.y += SEPARATOR;
        pager.empty = false;
        place_blocks(
            &mut pager,
            fonts,
            &mut layout,
            last.page,
            &document.endnotes,
        );
    }
    // Notes still waiting get pages of their own.
    while !pager.waiting.is_empty() && !pager.pages.is_empty() {
        let before = (pager.waiting.len(), pager.waiting.first().copied());
        pager.new_page(true);
        if (pager.waiting.len(), pager.waiting.first().copied()) == before {
            break; // a part taller than a page: left out
        }
    }
    layout.pages = pager.pages;
    (layout, pager.info, pager.notes, pieces)
}

/// The line above footnotes or endnotes, `width` long, centred on `y`.
fn separator(x: f32, y: f32, width: f32) -> Rect {
    Rect {
        x,
        y: y - 0.25,
        width,
        height: 0.5,
        color: [0, 0, 0],
    }
}

/// Place body blocks from the pager's position.
fn place_blocks(
    pager: &mut Pager,
    fonts: &Fonts,
    layout: &mut Layout,
    setup: PageSetup,
    blocks: &[Block],
) {
    let stretches = stretches(blocks);
    // A table is measured before the paragraphs ahead of it, so that a
    // heading kept with the next paragraph stays with its first rows.
    let mut next: Option<Grid> = None;
    for (n, stretch) in stretches.iter().enumerate() {
        match stretch {
            Stretch::Paragraphs(ps) => {
                next = match stretches.get(n + 1) {
                    Some(Stretch::Table(t)) => {
                        Some(Grid::measure(fonts, layout, setup, t, pager.values()))
                    }
                    _ => None,
                };
                let follow = next.as_ref().map_or(0.0, Grid::first_rows);
                flow(pager, fonts, layout, setup, ps, follow);
            }
            Stretch::Table(t) => {
                let grid = next
                    .take()
                    .unwrap_or_else(|| Grid::measure(fonts, layout, setup, t, pager.values()));
                grid.place(pager, fonts, layout);
            }
        }
    }
}

/// Place a run of body paragraphs, page by page, with the keep rules.
/// `follow` is the height that must stay with a last paragraph kept with
/// the next: the first rows of a table after the run.
fn flow(
    pager: &mut Pager,
    fonts: &Fonts,
    layout: &mut Layout,
    setup: PageSetup,
    paragraphs: &[&Paragraph],
    follow: f32,
) {
    // Paragraphs are measured just ahead of placement, as far as a keep
    // chain reaches, so only that stretch is held in memory.
    let mut window: VecDeque<Measured> = VecDeque::new();
    let mut measured = 0;
    let mut in_chain = false;
    for i in 0..paragraphs.len() {
        // A chain taller than a page isn't kept, so looking past that is moot.
        let page = pager.bottom - pager.top;
        while measured <= i
            || (measured < paragraphs.len()
                && window.back().is_some_and(|m| m.paragraph.style.keep_next)
                && window.iter().map(Measured::height).sum::<f32>() <= page)
        {
            if let Some(paragraph) = paragraphs.get(measured) {
                window.push_back(measure(
                    fonts,
                    layout,
                    setup,
                    paragraph,
                    spacing(paragraphs, measured),
                    pager.values(),
                    true,
                ));
            }
            measured += 1;
        }
        let chain = window.make_contiguous();
        let Some(m) = chain.first() else { break };
        if m.paragraph.style.page_break_before && !pager.empty {
            pager.new_page(false);
        }
        // Start a new page when what must stay together doesn't fit
        // here but does on a fresh page (where space before is dropped).
        // Only where a chain starts: an unkeepable chain fills pages as usual.
        let kept = (!pager.empty && !in_chain).then(|| kept_height(chain));
        if let Some(mut kept) = kept.flatten() {
            // A chain kept through the end of the run keeps the table after it.
            if measured >= paragraphs.len() && chain.iter().all(|m| m.paragraph.style.keep_next) {
                kept += follow;
            }
            let page = pager.bottom - pager.top;
            if pager.y + kept > pager.limit() + 0.01 && kept - m.before <= page + 0.01 {
                pager.new_page(true);
            }
        }
        if let Some((page, top)) = place_paragraph(pager, fonts, &mut layout.text, m) {
            mark(layout, m.paragraph, page, top);
        }
        in_chain = m.paragraph.style.keep_next;
        window.pop_front();
    }
}

/// Draw a page's header and footer: the header from its distance below
/// the top edge, the footer ending its distance above the bottom edge.
/// Then its footnotes, above the bottom of the body area.
fn draw_margins(
    document: &Document,
    fonts: &Fonts,
    layout: &mut Layout,
    index: usize,
    info: PageInfo,
    totals: &Rc<Totals>,
    notes: Option<(&PageNotes, &[Vec<Piece>])>,
) {
    let Some(section) = document.sections.get(info.section) else {
        return;
    };
    let Some(page) = layout.pages.get_mut(index).map(std::mem::take) else {
        return;
    };
    let setup = PageSetup {
        width: page.width,
        height: page.height,
        ..section.page
    };
    let mut pager = Pager::new(setup, Some(Rc::clone(totals)));
    pager.pages.push(page);
    pager.info.push(info);
    pager.section = info.section;
    pager.format = info.format;
    pager.bottom = f32::INFINITY;
    // Margins are measured for every page: count missing characters once,
    // in `margin_heights`.
    let missing = layout.missing;
    for (margins, header) in [(&section.headers, true), (&section.footers, false)] {
        let blocks = margins.for_page(info.first, info.number);
        let values = FieldValues {
            exact: true,
            ..pager.values()
        };
        let pieces = measure_blocks(fonts, layout, setup, blocks, values);
        let height: f32 = pieces.iter().map(Piece::height).sum();
        let top = if header {
            setup.header
        } else {
            setup.height - setup.footer - height
        };
        let at = (Cursor::default(), None, top, f32::INFINITY, false);
        draw_flow(&mut pager, fonts, layout, &pieces, setup, at, false);
    }
    if let Some((notes, pieces)) = notes.filter(|(n, _)| !n.parts.is_empty()) {
        let mut y = notes.bottom - notes.height;
        // A short line, or across the text area over a note continued.
        let width = if notes.continued {
            setup.width - setup.left - setup.right
        } else {
            144.0
        };
        if let Some(page) = pager.page() {
            page.rects
                .push(separator(setup.left, y + SEPARATOR / 2.0, width));
        }
        y += SEPARATOR;
        // Each part as far as layout planned it.
        for &(note, from, to, height) in &notes.parts {
            let Some(pieces) = pieces.get(note) else {
                continue;
            };
            draw_flow(
                &mut pager,
                fonts,
                layout,
                pieces,
                setup,
                (from, Some(to), y, f32::INFINITY, false),
                false,
            );
            y += height;
        }
    }
    layout.missing = missing;
    // A page break in a header would add pages: only the first is the page.
    if let (Some(slot), Some(page)) = (layout.pages.get_mut(index), pager.pages.into_iter().next())
    {
        *slot = page;
    }
}

type GlyphText = BTreeMap<FaceId, BTreeMap<u16, char>>;

/// Note the character a glyph draws, for `ToUnicode`; the first one wins.
fn record(text: &mut GlyphText, face: FaceId, glyph: u16, ch: char) {
    text.entry(face).or_default().entry(glyph).or_insert(ch);
}

/// Place a measured paragraph; returns the page and top of its first line.
fn place_paragraph(
    pager: &mut Pager,
    fonts: &Fonts,
    text: &mut GlyphText,
    m: &Measured,
) -> Option<(usize, f32)> {
    let mut start = None;
    let style = &m.paragraph.style;
    let (lines, heights) = (&m.lines, &m.heights);
    // Space before is dropped at the top of a page the text flowed onto.
    if !(pager.empty && pager.natural) {
        pager.y += m.before;
    }
    // Pictures text flows beside and the lines beside them go on the first
    // line's page: the next, if they fit there and not here.
    let page = pager.bottom - pager.top;
    // With room for the notes those lines refer to.
    let beside = m.lines.iter().take(m.beside_lines);
    let (notes, _) = pager.note_room(beside.flat_map(|l| m.notes_in(l)), pager.notes_fresh());
    let bound = m.bound + notes;
    // Lines too many to keep with it on any page: the picture alone.
    let keep = if bound <= page { bound } else { m.tall + notes };
    if keep > 0.0 && !pager.empty && keep <= page && pager.y + keep > pager.limit() + 0.01 {
        pager.new_page(true);
    }
    let mut index = 0;
    while index < lines.len() {
        let mut fit = 0;
        let mut y = pager.y;
        // A line fits with room for the start of its notes below it; once
        // drawn, its notes take room from the lines after it.
        let (mut limit, mut fresh) = (pager.limit(), pager.notes_fresh());
        for (line, &(h, b)) in lines.iter().zip(heights).skip(index) {
            let (_, h, _) = away(line, (h, b), index > 0);
            let (need, take) = pager.note_room(m.notes_in(line), fresh);
            if y + h + need > limit + 0.01 {
                break;
            }
            y += h;
            fit += 1;
            if take > 0.0 {
                limit = (limit - take).max(y);
                fresh = false;
            }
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
        // The lines beside a picture stay on its page, widow control aside.
        if index == 0 && count > 0 && fit >= m.beside_lines {
            count = count.max(m.beside_lines.min(remaining));
        }
        // The paragraph's top on this page.
        let paragraph_top = pager.y;
        for line_index in index..index + count {
            let (Some(line), Some(&(height, baseline))) =
                (lines.get(line_index), heights.get(line_index))
            else {
                break;
            };
            let top = pager.y;
            if line_index == 0 {
                start = Some((pager.pages.len().saturating_sub(1), top));
            }
            // Lines past the pictures' page: at full width.
            let (line, height, baseline) = away(line, (height, baseline), index > 0);
            emit_line(
                pager,
                fonts,
                text,
                m,
                &line,
                (top + baseline, paragraph_top),
            );
            pager.y += height;
            pager.empty = false;
            // Room for a body line, its gap aside.
            pager.line = height - line.gap;
            // Notes of the lines beside a picture go below it.
            let beside = index == 0 && line_index < m.beside_lines;
            let bottom = if beside { paragraph_top + m.tall } else { 0.0 };
            pager.commit_notes(pager.y.max(bottom));
            if line.page_break {
                pager.new_page(false);
            }
        }
        index += count;
        // A hard break already started the page; fit is measured afresh there.
        let broke = index > 0 && lines.get(index - 1).is_some_and(|l| l.page_break);
        if index < lines.len() && !broke {
            pager.new_page(true);
        }
    }
    let split = start.is_some_and(|(page, _)| page + 1 < pager.pages.len());
    pager.y += if split { m.space_after } else { m.after };
    start
}

/// `line` with its height and baseline; on a page its paragraph's pictures
/// aren't on (`away`), at full width and without the gap that clears them.
fn away(line: &Line, (height, baseline): (f32, f32), away: bool) -> (Cow<'_, Line>, f32, f32) {
    if !away || (line.inset == (0.0, 0.0) && line.gap == 0.0) {
        return (Cow::Borrowed(line), height, baseline);
    }
    let gap = line.gap;
    let moved = Line {
        inset: (0.0, 0.0),
        gap: 0.0,
        ..line.clone()
    };
    (Cow::Owned(moved), height - gap, baseline - gap)
}

/// Record where a heading or an anchored paragraph starts.
fn mark(layout: &mut Layout, paragraph: &Paragraph, page: usize, top: f32) {
    if let Some(level) = paragraph.outline {
        let mut title = String::new();
        for inline in &paragraph.inlines {
            match inline {
                Inline::Text(t, _) => title.push_str(t),
                Inline::Tab(_) | Inline::LineBreak => title.push(' '),
                _ => {}
            }
        }
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            layout.outline.push(OutlineItem {
                level,
                title,
                page,
                y: top,
            });
        }
    }
    // Bookmark names are unique in a document; a link goes to the first.
    for anchor in &paragraph.anchors {
        layout.anchors.push((anchor.clone(), page, top));
    }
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
    (baseline, paragraph_top): (f32, f32),
) {
    let style = &m.paragraph.style;
    let setup = pager.setup;
    let first = line.start == 0;
    let indent = style.indent_left + if first { style.first_line } else { 0.0 } + line.inset.0;
    let avail = setup.width
        - setup.left
        - setup.right
        - style.indent_left
        - style.indent_right
        - if first { style.first_line } else { 0.0 }
        - line.inset.0
        - line.inset.1;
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
    let values = pager.values();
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
        if let (Kind::Picture, Some(&picture)) = (item.kind, item.picture) {
            page.runs.extend(current.take());
            page.images.push(PlacedImage {
                x,
                y: baseline - picture.height,
                picture,
                behind: false,
            });
            if let Some(link) = item.style.link {
                page.links.push(LinkArea {
                    x,
                    y: baseline - picture.height,
                    width: picture.width,
                    height: picture.height,
                    link,
                });
            }
            continue;
        }
        if item.kind == Kind::Tab {
            page.runs.extend(current.take());
            // A tab inside a link, as before a contents entry's page number, is part of it.
            push_link(&mut page.links, item, x, width, baseline);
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
        let gap = if item.kind == Kind::Space && n >= after_tab {
            stretch
        } else {
            0.0
        };
        let at = |face, x| TextRun {
            face,
            size: item.size,
            color: s.color,
            x,
            y: baseline - item.rise,
            char_spacing: s.char_spacing,
            glyphs: Vec::new(),
        };
        if let Kind::Field(field) = item.kind {
            let mut gx = x;
            for (face, glyph, advance, _) in glyphs(fonts, s, item.size, &values.text(field), text)
            {
                push_glyph(&mut page.runs, &mut current, at(face, gx), (glyph, 0.0));
                gx += advance;
            }
        } else {
            push_glyph(
                &mut page.runs,
                &mut current,
                at(item.face, x),
                (item.glyph, gap),
            );
        }
        extra += gap;
        push_link(&mut page.links, item, x, width + gap, baseline);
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
    place_floats(page, setup, m, line, (baseline, paragraph_top));
    pager.pending.extend(m.notes_in(line));
}

/// Place the floating pictures anchored in `line`, which has its baseline
/// at `baseline`, in a paragraph whose top on this page is `paragraph_top`.
fn place_floats(
    page: &mut Page,
    setup: PageSetup,
    m: &Measured,
    line: &Line,
    (baseline, paragraph_top): (f32, f32),
) {
    // A picture text flows beside goes with its paragraph's first line,
    // whose top the text beside it was measured from.
    let here = |f: &&Floating| {
        if beside_text(f.2) {
            line.start == 0
        } else {
            line.start <= f.0 && (f.0 < line.end || line.last)
        }
    };
    if !m.floats.iter().any(|f| here(&f)) {
        return;
    }
    let index = m
        .lines
        .iter()
        .position(|l| l.start == line.start)
        .unwrap_or(0);
    // The text line's top, below the space that clears a picture.
    let gap = m.lines.get(index).map_or(0.0, |l| l.gap);
    let line_top = baseline - m.heights.get(index).map_or(0.0, |&(_, b)| b) + gap;
    for &(_, picture, position, link) in m.floats.iter().filter(here) {
        let (left, width) = across(setup, position.x_from);
        let (top, height) = match position.y_from {
            VFrom::Page => (0.0, setup.height),
            VFrom::Margin => (setup.top, setup.height - setup.top - setup.bottom),
            VFrom::TopMargin => (0.0, setup.top),
            VFrom::BottomMargin => (setup.height - setup.bottom, setup.bottom),
            VFrom::Paragraph => (paragraph_top, 0.0),
            VFrom::Line => (line_top, 0.0),
        };
        let y = if beside_text(position) {
            top + beside_top(setup, picture, position)
        } else {
            offset(position.y, top, height, picture.height)
        };
        let x = offset(position.x, left, width, picture.width);
        page.images.push(PlacedImage {
            x,
            y,
            picture: *picture,
            behind: position.behind,
        });
        if let Some(link) = link {
            page.links.push(LinkArea {
                x,
                y,
                width: picture.width,
                height: picture.height,
                link,
            });
        }
    }
}

/// The left edge and width of what a picture is positioned against.
fn across(setup: PageSetup, from: HFrom) -> (f32, f32) {
    match from {
        HFrom::Page => (0.0, setup.width),
        HFrom::Margin => (setup.left, setup.width - setup.left - setup.right),
        HFrom::LeftMargin => (0.0, setup.left),
        HFrom::RightMargin => (setup.width - setup.right, setup.right),
    }
}

/// Where a box of `size` starts at `offset` in the span from `start` of `extent`.
fn offset(offset: Offset, start: f32, extent: f32, size: f32) -> f32 {
    match offset {
        Offset::At(d) => start + d,
        Offset::Start => start,
        Offset::Center => start + (extent - size) / 2.0,
        Offset::End => start + extent - size,
    }
}

/// Add a glyph to the current run, or start a run like `at` with it.
fn push_glyph(
    runs: &mut Vec<TextRun>,
    current: &mut Option<TextRun>,
    at: TextRun,
    glyph: (u16, f32),
) {
    let same = current.as_ref().is_some_and(|r| {
        r.face == at.face
            && r.size == at.size
            && r.color == at.color
            && r.char_spacing == at.char_spacing
            && (r.y - at.y).abs() < 0.001
    });
    if !same {
        runs.extend(current.take());
        *current = Some(at);
    }
    if let Some(run) = current.as_mut() {
        run.glyphs.push(glyph);
    }
}

/// Add the area of `item` if it is in a link, extending the last area when
/// it continues it.
fn push_link(links: &mut Vec<LinkArea>, item: &Item, x: f32, width: f32, baseline: f32) {
    let Some(link) = item.style.link else { return };
    let area = LinkArea {
        x,
        y: baseline - item.rise - item.size * 0.9,
        width,
        height: item.size * 1.15,
        link,
    };
    if let Some(last) = links.last_mut() {
        if last.link == area.link
            && (last.y - area.y).abs() < 0.001
            && (last.height - area.height).abs() < 0.001
            && (last.x + last.width - area.x).abs() < 0.01
        {
            last.width += area.width;
            return;
        }
    }
    links.push(area);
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
    use crate::model::{
        Field, FieldKind, NumberFormat, PageSetup, PerPage, Section, SectionStart, TabAlign,
        TabStop,
    };
    use crate::test_util::{body, document, font, paragraph};
    use std::collections::HashSet;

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
            outline: None,
            anchors: Vec::new(),
        };
        let laid = layout(&document(vec![p]), &fonts);
        let runs = &laid.pages[0].runs;
        assert_eq!(runs.len(), 2);
        assert!((runs[1].x - (72.0 + 36.0)).abs() < 0.01);
    }

    #[test]
    fn a_picture_in_a_line_raises_it_and_sits_on_the_baseline() {
        use crate::model::{Picture, Sides};
        let fonts = fonts();
        let picture = Picture {
            image: 0,
            width: 50.0,
            height: 80.0,
            crop: Sides::default(),
        };
        let p = Paragraph {
            inlines: vec![
                Inline::Text("Before ".into(), body()),
                Inline::Picture(picture, body()),
                Inline::Text(" after".into(), body()),
            ],
            ..paragraph("", ParagraphStyle::default())
        };
        let laid = layout(&document(vec![p]), &fonts);
        let page = &laid.pages[0];
        let image = page.images[0];
        let baseline = page.runs[0].y;
        assert!((image.y + 80.0 - baseline).abs() < 0.01);
        assert!(image.y >= 72.0 - 0.01, "the line grew to hold it");
        assert!(page.runs[1].x >= image.x + 50.0, "text after it moves on");
    }

    #[test]
    fn a_float_takes_no_room_in_the_text() {
        use crate::model::{HFrom, Offset, Picture, Position, Sides, VFrom};
        let fonts = fonts();
        let picture = Picture {
            image: 0,
            width: 100.0,
            height: 50.0,
            crop: Sides::default(),
        };
        let at = |y_from| Position {
            x: Offset::Center,
            x_from: HFrom::Margin,
            y: Offset::At(5.0),
            y_from,
            behind: false,
            wrap: None,
        };
        let plain = document(vec![paragraph("Text", ParagraphStyle::default())]);
        let p = Paragraph {
            inlines: vec![
                Inline::Float(picture, at(VFrom::Paragraph), None),
                Inline::Text("Text".into(), body()),
                Inline::Float(picture, at(VFrom::Margin), None),
            ],
            ..paragraph("", ParagraphStyle::default())
        };
        let laid = layout(&document(vec![p]), &fonts);
        let page = &laid.pages[0];
        assert_eq!(page.runs, layout(&plain, &fonts).pages[0].runs);
        let xs: Vec<(f32, f32)> = page.images.iter().map(|i| (i.x, i.y)).collect();
        assert_eq!(xs, [(256.0, 77.0), (256.0, 77.0)]);
    }

    /// A paragraph of `words`, with a picture text flows beside on `side`,
    /// `width` by `height` at `x` across the text area.
    pub(super) fn beside(
        words: usize,
        x: Offset,
        (width, height): (f32, f32),
        side: WrapSide,
    ) -> Paragraph {
        use crate::model::{HFrom, Picture, Position, Sides, Wrap};
        let picture = Picture {
            image: 0,
            width,
            height,
            crop: Sides::default(),
        };
        let position = Position {
            x,
            x_from: HFrom::Margin,
            y: Offset::At(0.0),
            y_from: VFrom::Paragraph,
            behind: false,
            wrap: Some(Wrap {
                side,
                dist: Sides {
                    right: 10.0,
                    left: 10.0,
                    ..Sides::default()
                },
            }),
        };
        Paragraph {
            inlines: vec![
                Inline::Float(picture, position, None),
                Inline::Text("word ".repeat(words), body()),
            ],
            ..paragraph("", ParagraphStyle::default())
        }
    }

    #[test]
    fn text_flows_beside_a_picture_then_below_it() {
        let fonts = fonts();
        let p = beside(200, Offset::At(0.0), (100.0, 50.0), WrapSide::Wider);
        let laid = layout(&document(vec![p]), &fonts);
        let lines = lines(&laid, &fonts);
        // The picture's top is the first line's (72); its box, with the
        // distance, runs from 72 to 182 across.
        let (by, below): (Vec<&(f32, f32, f32)>, Vec<_>) =
            lines.iter().partition(|l| l.0 < 72.0 + 50.0);
        assert!(by.len() >= 2 && below.len() >= 2);
        assert!(by
            .iter()
            .all(|l| (l.1 - 182.0).abs() < 0.01 && l.2 <= 540.01));
        // A line whose top is beside the picture is still beside it.
        let next = below.first().map_or(0.0, |l| l.1);
        assert!(below.iter().skip(1).all(|l| (l.1 - 72.0).abs() < 0.01));
        assert!((next - 182.0).abs() < 0.01 || (next - 72.0).abs() < 0.01);
        assert_eq!(
            laid.pages[0].images.first().map(|i| (i.x, i.y)),
            Some((72.0, 72.0))
        );
    }

    #[test]
    fn text_beside_a_picture_keeps_to_the_side_asked_and_the_next_paragraph_goes_below() {
        let fonts = fonts();
        // At the right, text on its left; taller than its paragraph.
        let first = beside(60, Offset::End, (100.0, 200.0), WrapSide::Left);
        let next = paragraph("Next", ParagraphStyle::default());
        let laid = layout(&document(vec![first, next]), &fonts);
        let lines = lines(&laid, &fonts);
        let (by, below): (Vec<&(f32, f32, f32)>, Vec<_>) =
            lines.iter().partition(|l| l.0 < 72.0 + 200.0);
        assert!(by.len() >= 3);
        assert!(by
            .iter()
            .all(|l| (l.1 - 72.0).abs() < 0.01 && l.2 <= 430.01));
        // The next paragraph starts below the picture.
        assert_eq!(below.len(), 1);
    }

    #[test]
    fn a_picture_by_its_line_goes_below_the_gap_of_that_line() {
        use crate::model::{HFrom, Picture, Position, Sides};
        let fonts = fonts();
        // 158 pt beside the picture: the first line fits; the second, a wider
        // word, goes below the picture, with a picture placed by that line.
        let mut p = beside(0, Offset::Start, (300.0, 60.0), WrapSide::Wider);
        let marker = Position {
            x: Offset::Start,
            x_from: HFrom::Margin,
            y: Offset::At(0.0),
            y_from: VFrom::Line,
            behind: false,
            wrap: None,
        };
        let picture = Picture {
            image: 1,
            width: 5.0,
            height: 5.0,
            crop: Sides::default(),
        };
        p.inlines.extend([
            Inline::Text("First".into(), body()),
            Inline::LineBreak,
            Inline::Float(picture, marker, None),
            Inline::Text("x".repeat(40), body()),
        ]);
        let laid = layout(&document(vec![p]), &fonts);
        let marker = laid.pages[0].images.iter().find(|i| i.picture.image == 1);
        assert!(marker.is_some_and(|m| m.y >= 132.0 - 0.01), "{marker:?}");
    }

    #[test]
    fn a_tab_beside_a_picture_stops_at_the_room_left() {
        let fonts = fonts();
        let mut p = beside(0, Offset::End, (100.0, 50.0), WrapSide::Left);
        p.style.tabs = vec![stop(468.0, TabAlign::Right, Some('.'))];
        p.inlines.extend([
            Inline::Text("Entry".into(), body()),
            Inline::Tab(body()),
            Inline::Text("9".into(), body()),
        ]);
        let laid = layout(&document(vec![p]), &fonts);
        let lines = lines(&laid, &fonts);
        // The picture's box starts at 540 - 110 = 430.
        assert_eq!(lines.len(), 1);
        assert!((lines[0].2 - 430.0).abs() < 0.01, "{lines:?}");
    }

    #[test]
    fn a_word_wider_than_the_room_beside_a_picture_goes_below_it() {
        let fonts = fonts();
        // 78 pt beside the picture; the word takes more.
        let mut p = beside(0, Offset::Start, (380.0, 60.0), WrapSide::Wider);
        p.inlines
            .push(Inline::Text("Incomprehensibilities".into(), body()));
        let laid = layout(&document(vec![p]), &fonts);
        let lines = lines(&laid, &fonts);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].0 > 132.0 && (lines[0].1 - 72.0).abs() < 0.01,
            "{lines:?}"
        );
    }

    #[test]
    fn a_picture_too_tall_for_the_rest_of_the_page_takes_its_paragraph_to_the_next() {
        let fonts = fonts();
        let tall = beside(3, Offset::Start, (100.0, 400.0), WrapSide::Wider);
        // Its text fits on the page, below 400, but the picture doesn't.
        let mut paragraphs = filler(30);
        let filled = layout(&document(paragraphs.clone()), &fonts);
        assert!(filled.pages[0]
            .runs
            .last()
            .is_some_and(|r| r.y > 400.0 && r.y < 600.0));
        paragraphs.push(tall);
        let laid = layout(&document(paragraphs), &fonts);
        assert!(laid.pages[0].images.is_empty());
        let image = laid.pages[1].images.first().map(|i| i.y);
        assert_eq!(image, Some(72.0));
        assert!(laid.pages[1]
            .runs
            .first()
            .is_some_and(|r| r.x > 182.0 - 0.01));
    }

    #[test]
    fn a_picture_goes_with_its_paragraphs_first_line_wherever_its_anchor_is() {
        let fonts = fonts();
        let mut p = beside(0, Offset::Start, (100.0, 50.0), WrapSide::Wider);
        // The anchor ends a paragraph that continues on the next page.
        p.inlines.reverse();
        p.inlines
            .insert(0, Inline::Text("word ".repeat(1200), body()));
        let laid = layout(&document(vec![p]), &fonts);
        assert!(laid.pages.len() > 1);
        assert_eq!(laid.pages[0].images.len(), 1);
        assert!(laid.pages[1..].iter().all(|p| p.images.is_empty()));
    }

    #[test]
    fn a_picture_on_a_line_of_its_own_starts_below_one_text_flows_beside() {
        use crate::model::{HFrom, Picture, Position, Sides};
        let fonts = fonts();
        let first = beside(1, Offset::Start, (100.0, 200.0), WrapSide::Wider);
        let picture = Picture {
            image: 1,
            width: 300.0,
            height: 40.0,
            crop: Sides::default(),
        };
        let position = Position {
            x: Offset::Center,
            x_from: HFrom::Margin,
            y: Offset::At(0.0),
            y_from: VFrom::Line,
            behind: false,
            wrap: None,
        };
        let own = Paragraph {
            inlines: vec![Inline::Float(picture, position, None)],
            ..paragraph(
                "",
                ParagraphStyle {
                    line: LineSpacing::Exact(40.0),
                    ..ParagraphStyle::default()
                },
            )
        };
        let laid = layout(&document(vec![first, own]), &fonts);
        let below = laid.pages[0].images.iter().find(|i| i.picture.image == 1);
        assert!(
            below.is_some_and(|i| i.y >= 72.0 + 200.0 - 0.01),
            "{below:?}"
        );
    }

    #[test]
    fn a_heading_kept_with_a_picture_too_tall_for_the_page_goes_with_it() {
        let fonts = fonts();
        let mut heading = paragraph("Heading", ParagraphStyle::default());
        heading.style.keep_next = true;
        let tall = beside(3, Offset::Start, (100.0, 400.0), WrapSide::Wider);
        let mut paragraphs = filler(30);
        paragraphs.extend([heading, tall]);
        let laid = layout(&document(paragraphs), &fonts);
        assert!(
            page_text(&laid, 1).starts_with("Heading"),
            "{}",
            page_text(&laid, 1)
        );
    }

    #[test]
    fn the_next_paragraphs_picture_starts_below_one_text_flows_beside() {
        let fonts = fonts();
        let first = beside(1, Offset::Start, (100.0, 200.0), WrapSide::Wider);
        let mut second = beside(1, Offset::Start, (100.0, 50.0), WrapSide::Wider);
        if let Some(Inline::Float(p, ..)) = second.inlines.first_mut() {
            p.image = 1;
        }
        let laid = layout(&document(vec![first, second]), &fonts);
        let below = laid.pages[0].images.iter().find(|i| i.picture.image == 1);
        assert!(
            below.is_some_and(|i| i.y >= 72.0 + 200.0 - 0.01),
            "{below:?}"
        );
    }

    #[test]
    fn a_tall_paragraph_mark_meets_a_picture_below_the_text() {
        use crate::model::{HFrom, Picture, Position, Sides, Wrap};
        let fonts = fonts();
        // 11 pt text, a 24 pt mark; the picture starts 15 pt down.
        let picture = Picture {
            image: 0,
            width: 100.0,
            height: 50.0,
            crop: Sides::default(),
        };
        let position = Position {
            x: Offset::Start,
            x_from: HFrom::Margin,
            y: Offset::At(15.0),
            y_from: VFrom::Paragraph,
            behind: false,
            wrap: Some(Wrap {
                side: WrapSide::Wider,
                dist: Sides::default(),
            }),
        };
        let mut p = paragraph("word", ParagraphStyle::default());
        p.inlines.insert(0, Inline::Float(picture, position, None));
        p.mark.size = 24.0;
        let laid = layout(&document(vec![p]), &fonts);
        assert_eq!(lines(&laid, &fonts)[0].1, 172.0);
    }

    #[test]
    fn in_a_cell_the_lines_after_a_page_break_stay_with_the_picture() {
        use crate::model::PageSetup;
        let fonts = fonts();
        let mut p = beside(0, Offset::Start, (100.0, 30.0), WrapSide::Wider);
        p.inlines.push(Inline::Text("One".into(), body()));
        p.inlines.push(Inline::PageBreak);
        p.inlines.push(Inline::Text("Two".into(), body()));
        let values = FieldValues {
            page: 1,
            format: NumberFormat::Decimal,
            pages: 1,
            section_pages: 1,
            exact: false,
        };
        let setup = PageSetup::default();
        let mut laid = Layout::default();
        // Page breaks are ignored in a cell: both lines are beside it.
        let m = measure(&fonts, &mut laid, setup, &p, (0.0, 0.0), values, false);
        assert_eq!(m.beside_lines, 2);
        let m = measure(&fonts, &mut laid, setup, &p, (0.0, 0.0), values, true);
        assert_eq!(m.beside_lines, 1);
    }

    #[test]
    fn a_paragraph_split_from_its_picture_ends_without_clearing_it() {
        let fonts = fonts();
        // A picture taller than the page, near the page's foot.
        let p = beside(150, Offset::Start, (100.0, 650.0), WrapSide::Wider);
        let mut paragraphs = filler(40);
        paragraphs.push(p);
        paragraphs.push(paragraph("Next", ParagraphStyle::default()));
        let laid = layout(&document(paragraphs), &fonts);
        // "Next" follows the paragraph's last lines on the next page.
        let next = laid.pages.last().and_then(|p| p.runs.last()).map(|r| r.y);
        assert_eq!(laid.pages.len(), 2);
        assert!(next.is_some_and(|y| y < 300.0), "{next:?}");
    }

    #[test]
    fn a_picture_in_a_hanging_indent_takes_room() {
        let fonts = fonts();
        // The first line starts left of the indent, over the picture.
        let mut p = beside(3, Offset::At(20.0), (12.0, 12.0), WrapSide::Wider);
        if let Some(Inline::Float(_, position, _)) = p.inlines.first_mut() {
            if let Some(wrap) = &mut position.wrap {
                wrap.dist = crate::model::Sides::default();
            }
        }
        p.style.indent_left = 36.0;
        p.style.first_line = -18.0;
        let laid = layout(&document(vec![p]), &fonts);
        assert!(lines(&laid, &fonts)[0].1 >= 72.0 + 32.0 - 0.01);
    }

    #[test]
    fn a_picture_in_the_margin_goes_to_a_page_it_fits_on() {
        let fonts = fonts();
        let mut paragraphs = filler(40);
        paragraphs.push(beside(
            3,
            Offset::At(-150.0),
            (100.0, 300.0),
            WrapSide::Wider,
        ));
        let laid = layout(&document(paragraphs), &fonts);
        let page = laid
            .pages
            .iter()
            .position(|p| !p.images.is_empty())
            .unwrap_or(0);
        let image = laid.pages[page].images[0];
        assert!(image.y + 300.0 <= 720.0 + 0.01, "{}", image.y);
    }

    #[test]
    fn a_picture_with_more_lines_than_a_page_goes_with_its_first_notes() {
        let fonts = fonts();
        // The picture and its lines are taller than a page; the picture
        // fits below the filler, but not with the note of its first line.
        let mut p = beside(1500, Offset::Start, (100.0, 560.0), WrapSide::Wider);
        if let Some(Inline::Float(_, position, _)) = p.inlines.first_mut() {
            if let Some(wrap) = &mut position.wrap {
                wrap.dist.bottom = 100.0;
            }
        }
        p.inlines.insert(1, Inline::Note(0, "1".into(), body()));
        let mut paragraphs = filler(5);
        paragraphs.push(p);
        let mut doc = document(paragraphs);
        doc.footnotes = vec![vec![Block::Paragraph(paragraph(
            "noted",
            ParagraphStyle::default(),
        ))]];
        let laid = layout(&doc, &fonts);
        let page = laid
            .pages
            .iter()
            .position(|p| !p.images.is_empty())
            .unwrap_or(0);
        assert_eq!(page, 1);
        assert!(page_text(&laid, page).contains("noted"));
    }

    #[test]
    fn a_picture_in_the_margin_leaves_the_next_paragraph_where_it_is() {
        let fonts = fonts();
        let mut p = beside(3, Offset::At(-150.0), (100.0, 300.0), WrapSide::Wider);
        p.style.space_after = 0.0;
        let next = paragraph("Next", ParagraphStyle::default());
        let laid = layout(&document(vec![p, next]), &fonts);
        let lines = lines(&laid, &fonts);
        assert!(
            lines.last().is_some_and(|l| l.0 < 72.0 + 100.0),
            "{lines:?}"
        );
    }

    #[test]
    fn lines_split_from_their_picture_go_on_at_full_width() {
        let fonts = fonts();
        // A picture with its lines taller than a page, below some text:
        // the lines left over go on at full width.
        let mut p = beside(1500, Offset::Start, (100.0, 640.0), WrapSide::Wider);
        if let Some(Inline::Float(_, position, _)) = p.inlines.first_mut() {
            if let Some(wrap) = &mut position.wrap {
                wrap.dist.bottom = 20.0;
            }
        }
        let mut paragraphs = filler(10);
        paragraphs.push(p);
        let laid = layout(&document(paragraphs), &fonts);
        // The picture goes to a page it fits on; its lines go on from there.
        let page = laid
            .pages
            .iter()
            .position(|p| !p.images.is_empty())
            .unwrap_or(0);
        let image = laid.pages[page].images[0];
        assert!(image.y + 640.0 <= 720.0 + 0.01, "{}", image.y);
        let left = laid.pages[page + 1].runs.first().map(|r| r.x);
        assert_eq!(left, Some(72.0));
    }

    #[test]
    fn the_lines_beside_a_picture_stay_on_its_page() {
        let fonts = fonts();
        // The second line goes below the picture; near the foot of the page,
        // the picture and both lines move together.
        for height in (30..90).step_by(3) {
            let mut p = beside(0, Offset::Start, (300.0, height as f32), WrapSide::Wider);
            // Not by widow control.
            p.style.widow_control = false;
            p.inlines.extend([
                Inline::Text("First".into(), body()),
                Inline::LineBreak,
                Inline::Text("x".repeat(40), body()),
            ]);
            let mut paragraphs = filler(44);
            paragraphs.push(p);
            let laid = layout(&document(paragraphs), &fonts);
            let page = laid.pages.iter().position(|p| !p.images.is_empty());
            let last = laid.pages.len() - 1;
            assert_eq!(page, Some(last), "{height}");
            assert!(page_text(&laid, last).contains("First"), "{height}");
        }
    }

    #[test]
    fn a_page_break_ends_the_lines_kept_with_a_picture() {
        let fonts = fonts();
        // About 70 pt left below the filler: a picture that fits there,
        // beside a line and a page break, stays; the lines after the break
        // don't count.
        for height in 64..70 {
            let mut p = beside(0, Offset::Start, (100.0, height as f32), WrapSide::Wider);
            p.style.widow_control = false;
            p.inlines.push(Inline::Text("One".into(), body()));
            p.inlines.push(Inline::PageBreak);
            for _ in 0..8 {
                p.inlines.push(Inline::Text("More".into(), body()));
                p.inlines.push(Inline::LineBreak);
            }
            let mut paragraphs = filler(43);
            paragraphs.push(p);
            let laid = layout(&document(paragraphs), &fonts);
            assert_eq!(laid.pages[0].images.len(), 1, "{height}");
        }
    }

    #[test]
    fn a_picture_leaves_room_for_the_notes_of_the_lines_beside_it() {
        let fonts = fonts();
        // About 150 pt left: the picture and its line stay or move to the
        // next page, but the note never meets the picture.
        for height in (100..=140).step_by(10) {
            let height = height as f32;
            let mut p = beside(0, Offset::Start, (100.0, height), WrapSide::Wider);
            p.inlines.push(Inline::Text("Noted".into(), body()));
            let note = (0..4).map(|_| paragraph("note", ParagraphStyle::default()));
            let mut doc = with_note(p, note.collect());
            let mut blocks: Vec<Block> = filler(37).into_iter().map(Block::Paragraph).collect();
            blocks.append(&mut doc.sections[0].blocks);
            doc.sections[0].blocks = blocks;
            let laid = layout(&doc, &fonts);
            let page = laid
                .pages
                .iter()
                .position(|p| !p.images.is_empty())
                .unwrap_or(0);
            // The note starts on its reference's page.
            let text = page_text(&laid, page);
            assert!(text.contains("Noted") && text.contains("note"), "{height}");
            let picture = laid.pages[page].images[0];
            let note = laid.pages[page]
                .runs
                .iter()
                // Below it, not beside it.
                .filter(|r| r.y > picture.y && r.x < picture.x + 100.0)
                .map(|r| r.y)
                .fold(f32::INFINITY, f32::min);
            assert!(picture.y + height <= note, "{height}: {} {note}", picture.y);
        }
    }

    #[test]
    fn after_a_page_break_lines_go_on_without_the_picture() {
        let fonts = fonts();
        let mut p = beside(0, Offset::Start, (380.0, 300.0), WrapSide::Wider);
        p.inlines.push(Inline::Text("Intro".into(), body()));
        p.inlines.push(Inline::PageBreak);
        p.inlines
            .push(Inline::Text("Incomprehensibilities".into(), body()));
        let laid = layout(&document(vec![p]), &fonts);
        // At the top of the next page, not below where the picture was.
        let y = laid.pages[1].runs.first().map_or(0.0, |r| r.y);
        assert!(y < 72.0 + 20.0, "{y}");
    }

    #[test]
    fn a_picture_placed_past_the_page_stays_on_it() {
        let fonts = fonts();
        let p = beside(3, Offset::Start, (100.0, 200.0), WrapSide::Wider);
        let mut p = p;
        p.inlines.retain(|i| !matches!(i, Inline::Float(..)));
        let mut float = beside(0, Offset::Start, (100.0, 200.0), WrapSide::Wider).inlines;
        if let Some(Inline::Float(_, position, _)) = float.first_mut() {
            position.y = Offset::At(600.0);
        }
        p.inlines.splice(0..0, float);
        let laid = layout(&document(vec![p]), &fonts);
        let image = laid.pages[0].images[0];
        assert!(image.y + 200.0 <= 720.0 + 0.01, "{}", image.y);
    }

    #[test]
    fn text_with_too_little_room_beside_a_picture_goes_below_it() {
        let fonts = fonts();
        // 380 wide in the middle of 468, plus 10 each side: 34 left each side.
        let p = beside(10, Offset::Center, (380.0, 50.0), WrapSide::Wider);
        let laid = layout(&document(vec![p]), &fonts);
        let lines = lines(&laid, &fonts);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].0 > 72.0 + 50.0 && (lines[0].1 - 72.0).abs() < 0.01);
    }

    #[test]
    fn floats_in_the_margins_carry_their_links() {
        use crate::model::{HFrom, Offset, Picture, Position, Sides, VFrom};
        let fonts = fonts();
        let picture = Picture {
            image: 0,
            width: 40.0,
            height: 20.0,
            crop: Sides::default(),
        };
        let corner = Position {
            x: Offset::Center,
            x_from: HFrom::RightMargin,
            y: Offset::End,
            y_from: VFrom::BottomMargin,
            behind: false,
            wrap: None,
        };
        let p = Paragraph {
            inlines: vec![Inline::Float(picture, corner, Some(0))],
            ..paragraph("", ParagraphStyle::default())
        };
        let laid = layout(&document(vec![p]), &fonts);
        let page = &laid.pages[0];
        // Centred in the 72 pt right margin, at the page's foot.
        assert_eq!((page.images[0].x, page.images[0].y), (556.0, 772.0));
        let link = page.links[0];
        assert_eq!(
            (link.x, link.y, link.width, link.height, link.link),
            (556.0, 772.0, 40.0, 20.0, 0)
        );
    }

    #[test]
    fn a_float_by_its_paragraph_goes_by_the_part_on_its_page() {
        use crate::model::{HFrom, Offset, Picture, Position, Sides, VFrom};
        let fonts = fonts();
        let picture = Picture {
            image: 0,
            width: 40.0,
            height: 20.0,
            crop: Sides::default(),
        };
        let position = Position {
            x: Offset::Start,
            x_from: HFrom::Margin,
            y: Offset::At(5.0),
            y_from: VFrom::Paragraph,
            behind: false,
            wrap: None,
        };
        let spacer = ParagraphStyle {
            space_before: 600.0,
            ..ParagraphStyle::default()
        };
        // Starts at the foot of page 1; the picture is in its last line, on page 2.
        let long = Paragraph {
            inlines: vec![
                Inline::Text("word ".repeat(200), body()),
                Inline::Float(picture, position, None),
            ],
            ..paragraph("", ParagraphStyle::default())
        };
        let laid = layout(&document(vec![paragraph("x", spacer), long]), &fonts);
        assert!(
            laid.pages[0].runs.len() > 1,
            "the paragraph starts on page 1"
        );
        assert!(laid.pages[0].images.is_empty());
        let image = laid.pages[1].images[0];
        assert_eq!((image.x, image.y), (72.0, 77.0));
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
            outline: None,
            anchors: Vec::new(),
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
            outline: None,
            anchors: Vec::new(),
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

    /// `body` with footnote 0, of `note`, referred to at its end.
    fn with_note(mut body: Paragraph, note: Vec<Paragraph>) -> Document {
        body.inlines
            .push(Inline::Note(0, "1".into(), body.mark.clone()));
        let mut doc = document(vec![body]);
        doc.footnotes = vec![note.into_iter().map(Block::Paragraph).collect()];
        doc
    }

    /// Runs on `page` whose baseline is below `y`.
    fn runs_below(laid: &Layout, page: usize, y: f32) -> usize {
        laid.pages[page].runs.iter().filter(|r| r.y > y).count()
    }

    #[test]
    fn footnotes_go_at_the_foot_of_their_page() {
        let fonts = fonts();
        let doc = with_note(
            paragraph("Text", ParagraphStyle::default()),
            vec![lines_paragraph(2)],
        );
        let laid = layout(&doc, &fonts);
        assert_eq!(laid.pages.len(), 1);
        // Two lines of 13.43 pt and the separator above them end at the margin.
        let top = 720.0 - 2.0 * 13.43 - SEPARATOR;
        assert_eq!(runs_below(&laid, 0, top), 2);
        assert!(
            page_text(&laid, 0).ends_with("line 0|line 1"),
            "{}",
            page_text(&laid, 0)
        );
        let rule = laid.pages[0].rects[0];
        assert!(
            (rule.y - (top + 5.75)).abs() < 0.05 && rule.width == 144.0,
            "{rule:?}"
        );
    }

    #[test]
    fn a_long_footnote_continues_on_the_next_page() {
        let fonts = fonts();
        let laid = layout(
            &with_note(lines_paragraph(40), vec![lines_paragraph(20)]),
            &fonts,
        );
        assert_eq!(laid.pages.len(), 2);
        // Below 40 lines, room for 7 lines of the note.
        let body_end = 72.0 + 40.0 * 13.43;
        assert_eq!(runs_below(&laid, 0, body_end), 7);
        assert_eq!(laid.pages[1].runs.len(), 13);
        assert!(page_text(&laid, 1).starts_with("line 7"));
        // Across the text area over a continued note.
        assert_eq!(laid.pages[1].rects[0].width, 468.0);
    }

    #[test]
    fn a_line_moves_with_its_footnote() {
        let fonts = fonts();
        // The last line fits, but the note's first line doesn't below it.
        let laid = layout(
            &with_note(lines_paragraph(48), vec![lines_paragraph(1)]),
            &fonts,
        );
        assert_eq!(laid.pages.len(), 2);
        let second = page_text(&laid, 1);
        assert!(
            second.contains("line 471") && second.ends_with("line 0"),
            "{second}"
        );
        assert!(laid.pages[0].rects.is_empty(), "no notes on page 1");
    }

    #[test]
    fn a_note_taller_than_a_page_holds_back_no_other() {
        let fonts = fonts();
        let mut huge = paragraph("Huge", ParagraphStyle::default());
        huge.inlines = vec![Inline::Text(
            "H".into(),
            RunStyle {
                size: 900.0,
                ..body()
            },
        )];
        let mut first = paragraph("One", ParagraphStyle::default());
        first.inlines.push(Inline::Note(0, "1".into(), body()));
        let mut second = paragraph("Two", ParagraphStyle::default());
        second.inlines.push(Inline::Note(1, "2".into(), body()));
        let mut doc = document(vec![first, second]);
        doc.footnotes = vec![
            vec![Block::Paragraph(huge)],
            vec![Block::Paragraph(lines_paragraph(1))],
        ];
        let laid = layout(&doc, &fonts);
        let all: String = (0..laid.pages.len()).map(|p| page_text(&laid, p)).collect();
        assert!(all.contains("line 0"), "{all}");
    }

    #[test]
    fn continued_notes_leave_room_for_the_body() {
        let fonts = fonts();
        let mut doc = with_note(lines_paragraph(40), vec![lines_paragraph(120)]);
        let after = paragraph("After", ParagraphStyle::default());
        doc.sections[0].blocks.push(Block::Paragraph(after));
        let laid = layout(&doc, &fonts);
        // Page 2 holds the body's next line above the rest of the note.
        let page = &laid.pages[1];
        assert!(page_text(&laid, 1).starts_with("After"));
        assert!(page.runs[0].y < page.rects[0].y, "the body above the notes");
    }

    #[test]
    fn endnotes_follow_the_last_section() {
        let fonts = fonts();
        let mut doc = document(vec![paragraph("Text", ParagraphStyle::default())]);
        doc.endnotes = vec![Block::Paragraph(paragraph(
            "The end",
            ParagraphStyle::default(),
        ))];
        let laid = layout(&doc, &fonts);
        assert_eq!(page_text(&laid, 0), "Text|The end");
        let rule = laid.pages[0].rects[0];
        assert!((rule.y - (72.0 + 13.43 + 5.75)).abs() < 0.05, "{rule:?}");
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
            outline: None,
            anchors: Vec::new(),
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

    fn field(kind: FieldKind, format: Option<NumberFormat>) -> Inline {
        Inline::Field(Field { kind, format }, body())
    }

    /// Text of a page's runs, with glyph ids mapped back through `layout.text`.
    fn page_text(laid: &Layout, page: usize) -> String {
        let mut out = String::new();
        let mut last_y = None;
        for run in &laid.pages[page].runs {
            if last_y.is_some_and(|y: f32| (y - run.y).abs() > 0.01) {
                out.push('|');
            }
            last_y = Some(run.y);
            let map = &laid.text[&run.face];
            out.extend(
                run.glyphs
                    .iter()
                    .map(|(g, _)| map.get(g).copied().unwrap_or('?')),
            );
        }
        out
    }

    #[test]
    fn a_tall_header_pushes_the_body_down_and_footers_sit_above_their_distance() {
        let fonts = fonts();
        let plain = layout(&document(vec![lines_paragraph(1)]), &fonts);
        let mut doc = document(vec![lines_paragraph(1)]);
        doc.sections[0].headers.default = vec![Block::Paragraph(lines_paragraph(5))].into();
        doc.sections[0].footers.default = vec![Block::Paragraph(lines_paragraph(1))].into();
        let laid = layout(&doc, &fonts);
        let runs = &laid.pages[0].runs;
        // Body first, then five header lines and the footer line.
        assert_eq!(runs.len(), 7);
        let header_bottom = 36.0 + 5.0 * 13.43;
        assert!(runs[0].y > plain.pages[0].runs[0].y, "body moved down");
        assert!(runs[0].y > header_bottom, "{} > {header_bottom}", runs[0].y);
        assert!(
            (runs[1].y - plain.pages[0].runs[0].y + 36.0).abs() < 0.01,
            "header at 36 pt"
        );
        let footer = runs[6].y;
        assert!(
            footer < 792.0 - 36.0 && footer > 792.0 - 36.0 - 13.43,
            "{footer}"
        );
    }

    #[test]
    fn reserves_room_for_the_longest_page_number() {
        let fonts = fonts();
        let mut doc = document(vec![lines_paragraph(400)]);
        let section = &mut doc.sections[0];
        // Room below the body for one footer line, not two.
        section.page.width = 2.0 * 72.0 + 100.0;
        section.page.bottom = section.page.footer + 18.0;
        section.numbering.start = Some(99);
        section.numbering.format = NumberFormat::CardinalText;
        section.footers.default = vec![Block::Paragraph(Paragraph {
            inlines: vec![
                Inline::Text("Page ".into(), body()),
                field(FieldKind::Page, None),
            ],
            ..lines_paragraph(1)
        })]
        .into();
        let laid = layout(&doc, &fonts);
        let text = |run: &TextRun| -> String {
            let map = &laid.text[&run.face];
            run.glyphs.iter().filter_map(|(g, _)| map.get(g)).collect()
        };
        // Body bottom, footer top and footer lines of a page.
        let page = |index: usize| {
            let (body, footer): (Vec<&TextRun>, Vec<&TextRun>) = laid.pages[index]
                .runs
                .iter()
                .partition(|r| text(r).starts_with("line"));
            let bottom = body.iter().map(|r| r.y).fold(0.0, f32::max);
            let top = footer.iter().map(|r| r.y).fold(f32::MAX, f32::min);
            let lines = footer.iter().map(|r| r.y.to_bits()).collect::<HashSet<_>>();
            (bottom, top, lines.len())
        };
        // "Page Ninety-nine" fits a line, and its page keeps its body.
        let (full, _, lines) = page(0);
        assert_eq!(lines, 1);
        // "Page One hundred one" and longer don't: the body stops a line
        // above them, on every such page, those text moved onto included.
        let mut wrapped = 0;
        for index in 1..laid.pages.len() {
            let (bottom, top, lines) = page(index);
            if lines == 2 {
                wrapped += 1;
                // A line (about 12.7 pt) between the baselines would touch.
                assert!(bottom + 20.0 < top, "page {index}: {bottom}, {top}");
                assert!(full > bottom + 10.0, "page 99's body keeps its room");
            }
        }
        assert!(wrapped > 0, "some numbers take a second line");
    }

    #[test]
    fn fills_page_fields_per_page_with_section_numbering() {
        let fonts = fonts();
        let footer = |format| {
            vec![Block::Paragraph(Paragraph {
                inlines: vec![
                    field(FieldKind::Page, format),
                    Inline::Text("/".into(), body()),
                    field(FieldKind::SectionPages, None),
                    Inline::Text("/".into(), body()),
                    field(FieldKind::Pages, None),
                ],
                ..lines_paragraph(1)
            })]
        };
        let mut doc = document(vec![lines_paragraph(60)]);
        doc.sections[0].footers.default = footer(Some(NumberFormat::LowerRoman)).into();
        doc.sections[0].footers.first = Some(Rc::default());
        let mut second = Section::new(
            PageSetup::default(),
            vec![Block::Paragraph(lines_paragraph(1))],
        );
        second.start = SectionStart::OddPage;
        second.numbering.start = Some(2);
        second.footers.default = footer(None).into();
        doc.sections.push(second);
        let laid = layout(&doc, &fonts);
        // Two body pages, then a blank one: the next section's first number,
        // 2, is even, and it must start on an odd page.
        assert_eq!(laid.pages.len(), 4);
        let texts: Vec<String> = (0..4).map(|p| page_text(&laid, p)).collect();
        assert!(!texts[0].contains('/'), "no footer on the first page");
        assert!(texts[1].ends_with("ii/3/4"), "{}", texts[1]);
        assert!(
            texts[2].ends_with("iii/3/4"),
            "blank page keeps the footer: {}",
            texts[2]
        );
        assert!(texts[3].ends_with("2/1/4"), "{}", texts[3]);
    }

    #[test]
    fn an_even_page_section_adds_no_page_when_it_already_falls_even() {
        let mut doc = document(vec![lines_paragraph(1)]);
        let mut next = Section::new(
            PageSetup::default(),
            vec![Block::Paragraph(lines_paragraph(1))],
        );
        next.start = SectionStart::EvenPage;
        doc.sections.push(next);
        assert_eq!(layout(&doc, &fonts()).pages.len(), 2);
        let mut continuous = Section::new(
            PageSetup::default(),
            vec![Block::Paragraph(lines_paragraph(1))],
        );
        continuous.start = SectionStart::Continuous;
        doc.sections.push(continuous);
        assert_eq!(layout(&doc, &fonts()).pages.len(), 2);
    }

    #[test]
    fn records_link_areas_headings_and_anchors() {
        let fonts = fonts();
        let mut linked = body();
        linked.link = Some(0);
        let mut heading = paragraph("Results", ParagraphStyle::default());
        heading.outline = Some(1);
        heading.anchors = vec!["results".into()];
        let laid = layout(
            &document(vec![
                lines_paragraph(50),
                Paragraph {
                    inlines: vec![
                        Inline::Text("see ".into(), body()),
                        Inline::Text("the site".into(), linked.clone()),
                        Inline::Text(" now".into(), body()),
                    ],
                    ..lines_paragraph(1)
                },
                heading,
            ]),
            &fonts,
        );
        let links = &laid.pages[1].links;
        assert_eq!(links.len(), 1, "one area for the two linked words");
        assert!(links[0].x > 72.0 && links[0].width > 20.0);
        assert_eq!(laid.outline.len(), 1);
        let item = &laid.outline[0];
        assert_eq!(
            (item.level, item.title.as_str(), item.page),
            (1, "Results", 1)
        );
        assert_eq!(laid.anchors, [("results".to_string(), 1, item.y)]);
    }

    fn page_footer() -> PerPage<Rc<[Block]>> {
        PerPage {
            default: vec![Block::Paragraph(Paragraph {
                inlines: vec![field(FieldKind::Page, None)],
                ..lines_paragraph(1)
            })]
            .into(),
            ..PerPage::default()
        }
    }

    #[test]
    fn an_odd_page_start_after_a_page_break_keeps_the_empty_page_blank() {
        let mut first = lines_paragraph(1);
        first.inlines.push(Inline::PageBreak); // page 2 is left empty
        let mut doc = document(vec![first]);
        let mut next = Section::new(
            PageSetup::default(),
            vec![Block::Paragraph(lines_paragraph(1))],
        );
        next.start = SectionStart::OddPage;
        next.footers = page_footer();
        doc.sections.push(next);
        let laid = layout(&doc, &fonts());
        assert_eq!(laid.pages.len(), 3);
        assert_eq!(page_text(&laid, 1), "", "page 2 stays blank");
        assert!(page_text(&laid, 2).ends_with('3'));
    }

    #[test]
    fn a_continuous_section_shares_the_page_and_restarts_on_the_next() {
        let mut doc = document(vec![lines_paragraph(1)]);
        doc.sections[0].numbering.format = NumberFormat::LowerRoman;
        let mut body = lines_paragraph(1);
        body.inlines = vec![field(FieldKind::Page, None)];
        let mut next = Section::new(
            PageSetup::default(),
            vec![
                Block::Paragraph(body),
                Block::Paragraph(lines_paragraph(60)),
            ],
        );
        next.start = SectionStart::Continuous;
        next.numbering.start = Some(7);
        next.footers = page_footer();
        doc.sections.push(next);
        let laid = layout(&doc, &fonts());
        // The shared page is numbered as the first section numbers it.
        assert!(
            page_text(&laid, 0).starts_with("line 0|i|"),
            "{}",
            page_text(&laid, 0)
        );
        assert!(
            page_text(&laid, 1).ends_with('7'),
            "{}",
            page_text(&laid, 1)
        );
    }

    #[test]
    fn counts_a_missing_character_in_a_footer_once() {
        let mut doc = document(vec![lines_paragraph(200)]);
        doc.sections[0].footers.default = vec![Block::Paragraph(paragraph(
            "\u{4E2D}",
            ParagraphStyle::default(),
        ))]
        .into();
        let laid = layout(&doc, &fonts());
        assert!(laid.pages.len() > 3);
        assert_eq!(laid.missing, 1);
    }

    #[test]
    fn a_fixed_top_margin_ignores_a_tall_header() {
        let mut doc = document(vec![lines_paragraph(1)]);
        doc.sections[0].headers.default = vec![Block::Paragraph(lines_paragraph(5))].into();
        doc.sections[0].page.top_fixed = true;
        let laid = layout(&doc, &fonts());
        let plain = layout(&document(vec![lines_paragraph(1)]), &fonts());
        assert_eq!(laid.pages[0].runs[0].y, plain.pages[0].runs[0].y);
    }
}
