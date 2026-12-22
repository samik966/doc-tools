//! From a page's characters to paragraphs in reading order:
//!
//! 1. Characters become fragments: runs on one baseline, in content order,
//!    broken where the text jumps back or leaves a gap wider than a word's.
//! 2. Recursive XY-cut orders the fragments: a region is cut along its
//!    widest band of white space, a column gutter before a gap between
//!    lines, down to blocks of a single column.
//! 3. Fragments of a block on one baseline form a line; lines join into
//!    paragraphs unless the spacing, size, indent or a short line before
//!    says a new one starts.
//! 4. Each paragraph gets its alignment, indents, spacing and runs; large
//!    or bold short paragraphs become headings, paragraphs that start with
//!    a bullet or a number become list items, and a dot leader a tab.
//!
//! Tables are taken out before step 2: drawn ones by their lines (see
//! `table`), borderless ones as rows of text aligned in columns. Their
//! cells' lines become paragraphs the same way.

use crate::table::{self, Border, Grid, GridCell};
use crate::text::{Glyph, PageText};

/// Horizontal alignment, as `w:jc` writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// Text in one style.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub font: u16,
    /// In points, to half a point.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    pub runs: Vec<Run>,
    pub align: Align,
    /// Left indent of the lines after the first, and the first line's
    /// offset from it, in points.
    pub indent: f32,
    pub first_line: f32,
    /// Space above, beyond the line's own height, in points.
    pub before: f32,
    /// Baseline to baseline, in points; 0 for a single line.
    pub line: f32,
    /// Heading level, from 1.
    pub heading: Option<u8>,
    /// Starts a page.
    pub page_break: bool,
    /// The page it starts on.
    pub page: usize,
    /// A list item: the list (from 1, as `w:numId`) and its level (from 0).
    pub list: Option<(usize, u8)>,
    /// A right tab stop with a dot leader, from the text area's left edge,
    /// in points; the text holds the tab.
    pub tab: Option<f32>,
    /// Its dominant size, for heading levels.
    size: f32,
    /// The bullet or number it starts with, before lists are settled.
    marker: Option<Marker>,
}

/// A bullet or number at the start of a paragraph.
#[derive(Debug, Clone, PartialEq)]
struct Marker {
    format: Format,
    value: u32,
    /// A letter that is also a Roman numeral: its value as one.
    roman: Option<u32>,
    /// Where the marker and the text after it start, from the left edge.
    x: f32,
    text: f32,
    /// From the marker's end to the text.
    gap: f32,
    /// The marker's characters, to take out of the runs.
    chars: usize,
    /// One line: it needs a list item next to it to be one.
    single: bool,
}

/// How a list level is numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Bullet(char),
    Number(Numbering, Punct),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Numbering {
    Decimal,
    LowerLetter,
    UpperLetter,
    LowerRoman,
    UpperRoman,
}

/// What surrounds a number: `1.`, `1)` or `(1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Punct {
    Dot,
    Paren,
    Parens,
}

/// A list's levels, from 0: the format and first number of each used.
pub type List = Vec<Option<(Format, u32)>>;

/// A table: column widths and row heights in points, its cells, and where
/// it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<f32>,
    pub rows: Vec<f32>,
    pub cells: Vec<Cell>,
    /// The first row repeats on every page.
    pub header: bool,
    /// From the text area's left edge to the table's.
    pub indent: f32,
    /// Space between a cell's side and its text.
    pub margin: f32,
    pub page: usize,
    pub page_break: bool,
    pub before: f32,
}

/// A cell: the rows and columns it covers (end exclusive), borders (top,
/// right, bottom, left), shading and paragraphs.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub r0: usize,
    pub c0: usize,
    pub r1: usize,
    pub c1: usize,
    pub borders: [Option<Border>; 4],
    pub fill: Option<[u8; 3]>,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

/// A document's content: each page's setup, the blocks in reading order,
/// and the lists their paragraphs number in.
#[derive(Debug, Default)]
pub struct Flow {
    pub setups: Vec<Setup>,
    pub blocks: Vec<Block>,
    pub lists: Vec<List>,
}

impl Flow {
    /// Every paragraph, those in tables included.
    pub fn paragraphs(&self) -> Vec<&Paragraph> {
        let mut out = Vec::new();
        for block in &self.blocks {
            match block {
                Block::Paragraph(p) => out.push(p),
                Block::Table(t) => out.extend(t.cells.iter().flat_map(|c| &c.paragraphs)),
            }
        }
        out
    }
}

/// The text area of a page: margins in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Characters on one baseline, from the page's glyphs `start..end`.
#[derive(Debug, Clone, Copy)]
struct Fragment {
    page: usize,
    start: usize,
    end: usize,
    x0: f32,
    x1: f32,
    top: f32,
    bottom: f32,
    baseline: f32,
    size: f32,
}

/// A line in reading order, with the column it is in.
#[derive(Debug, Clone)]
struct Line {
    /// The fragments, left to right.
    parts: Vec<Fragment>,
    x0: f32,
    x1: f32,
    baseline: f32,
    size: f32,
    frame: Frame,
}

/// The horizontal extent lines are aligned in: a column found by a
/// vertical cut, or the page's text area.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    x0: f32,
    x1: f32,
    column: bool,
}

/// Fragments break at gaps wider than this, in ems: wider than the
/// spaces of justified text, narrower than a column gutter.
const FRAGMENT_GAP: f32 = 1.5;
/// A vertical cut needs a gutter at least this wide, in ems of the
/// region's text.
const GUTTER: f32 = 1.0;
/// Pages hold at most this many fragments for ordering; beyond it, the
/// rest follow in content order.
const MAX_FRAGMENTS: usize = 20_000;

fn fragments(page: usize, glyphs: &[Glyph]) -> Vec<Fragment> {
    let mut out: Vec<Fragment> = Vec::new();
    for (i, g) in glyphs.iter().enumerate() {
        let size = g.size.max(0.1);
        let top = g.y - 0.8 * size;
        let bottom = g.y + 0.25 * size;
        if let Some(f) = out.last_mut().filter(|f| {
            f.end == i
                && (g.y - f.baseline).abs() <= 0.25 * f.size.max(size)
                && g.x >= f.x1 - 0.3 * size
                && g.x - f.x1 <= FRAGMENT_GAP * size
        }) {
            f.end = i + 1;
            if g.ch != ' ' {
                f.x1 = f.x1.max(g.x + g.width);
            }
            f.top = f.top.min(top);
            f.bottom = f.bottom.max(bottom);
            f.size = f.size.max(size);
            continue;
        }
        if g.ch == ' ' {
            continue; // spaces don't start fragments
        }
        out.push(Fragment {
            page,
            start: i,
            end: i + 1,
            x0: g.x,
            x1: g.x + g.width,
            top,
            bottom,
            baseline: g.y,
            size,
        });
    }
    out
}

/// The gaps between the intervals `spans`: width and middle, in order.
fn gaps(mut spans: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let Some(mut reach) = spans.first().map(|s| s.1) else {
        return out;
    };
    for &(start, end) in spans.iter().skip(1) {
        if start > reach {
            out.push((start - reach, (reach + start) / 2.0));
        }
        reach = reach.max(end);
    }
    out
}

/// The widest of `gaps`, and the middles of every gap as wide, give or
/// take half a point: cut at all at once, a region of many equal gaps (a
/// form, a table) takes one pass rather than one per gap.
fn widest(gaps: &[(f32, f32)]) -> Option<(f32, Vec<f32>)> {
    let width = gaps.iter().map(|g| g.0).reduce(f32::max)?;
    let at = gaps
        .iter()
        .filter(|g| g.0 >= width - 0.5)
        .map(|g| g.1)
        .collect();
    Some((width, at))
}

/// `items` split at the positions `at`, ascending, by `key`'s end.
fn split(
    frags: &[Fragment],
    items: &[usize],
    at: &[f32],
    end: impl Fn(&Fragment) -> f32,
) -> Vec<Vec<usize>> {
    let mut parts = vec![Vec::new(); at.len() + 1];
    for &i in items {
        let Some(f) = frags.get(i) else { continue };
        let part = at.partition_point(|&a| a < end(f));
        if let Some(p) = parts.get_mut(part) {
            p.push(i);
        }
    }
    parts
}

/// Order `frags` by recursive XY-cut: blocks in reading order, each with
/// the horizontal extent of the column it lies in.
fn xy_cut(frags: &[Fragment], page: Frame) -> Vec<(Vec<usize>, Frame)> {
    let mut out = Vec::new();
    // Work in reverse, so that the first region is taken first.
    let mut stack = vec![((0..frags.len()).collect::<Vec<_>>(), page)];
    while let Some((items, frame)) = stack.pop() {
        let get = |i: &usize| frags.get(*i);
        if items.len() <= 1 {
            out.push((items, frame));
            continue;
        }
        let mut sizes: Vec<f32> = items.iter().filter_map(get).map(|f| f.size).collect();
        sizes.sort_by(f32::total_cmp);
        let em = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
        let gutter = widest(&gaps(
            items.iter().filter_map(get).map(|f| (f.x0, f.x1)).collect(),
        ))
        .filter(|g| g.0 >= GUTTER * em);
        // Columns hold prose: in each, most lines fill it. Short entries
        // between gaps are a list or a table, read by rows.
        let columns = gutter.as_ref().and_then(|(width, at)| {
            let parts = split(frags, &items, at, |f| f.x1);
            parts
                .iter()
                .all(|p| prose(frags, p.clone()))
                .then_some((*width, parts))
        });
        let rows = widest(&gaps(
            items
                .iter()
                .filter_map(get)
                .map(|f| (f.top, f.bottom))
                .collect(),
        ));
        match (columns, rows) {
            // A gutter wins over a gap between lines no wider than it.
            (Some((width, parts)), rows) if rows.as_ref().is_none_or(|r| width >= r.0) => {
                for part in parts.into_iter().rev() {
                    let (x0, x1) = part
                        .iter()
                        .filter_map(get)
                        .fold((f32::MAX, f32::MIN), |(a, b), f| (a.min(f.x0), b.max(f.x1)));
                    stack.push((
                        part,
                        Frame {
                            x0,
                            x1,
                            column: true,
                        },
                    ));
                }
            }
            (_, Some((_, at))) => {
                // Some band has a gutter of its own: columns below or above
                // a full-width part. Cut at the widest gaps, so that they
                // stay whole. Otherwise (a single column, or a gutter that
                // isn't between columns) the bands are the blocks.
                let bands = bands(frags, items);
                let below = gutter.is_none()
                    && bands.iter().any(|band| {
                        widest(&gaps(
                            band.iter().filter_map(get).map(|f| (f.x0, f.x1)).collect(),
                        ))
                        .is_some_and(|g| g.0 >= GUTTER * em)
                    });
                if below {
                    let items: Vec<usize> = bands.into_iter().flatten().collect();
                    for part in split(frags, &items, &at, |f| f.bottom).into_iter().rev() {
                        stack.push((part, frame));
                    }
                } else {
                    out.extend(bands.into_iter().map(|band| (band, frame)));
                }
            }
            (_, None) => out.push((items, frame)),
        }
    }
    out
}

/// Most of the lines of `items` fill their width, as in a column of prose.
fn prose(frags: &[Fragment], items: Vec<usize>) -> bool {
    let rows: Vec<(f32, f32)> = bands(frags, items)
        .iter()
        .map(|band| {
            band.iter()
                .filter_map(|i| frags.get(*i))
                .fold((f32::MAX, f32::MIN), |(a, b), f| (a.min(f.x0), b.max(f.x1)))
        })
        .collect();
    let (x0, x1) = rows
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), r| (a.min(r.0), b.max(r.1)));
    let full = rows.iter().filter(|r| r.1 - r.0 >= 0.7 * (x1 - x0)).count();
    rows.len() >= 2 && 2 * full >= rows.len()
}

/// `items` in bands from top to bottom: fragments whose heights overlap,
/// one after another.
fn bands(frags: &[Fragment], mut items: Vec<usize>) -> Vec<Vec<usize>> {
    let top = |i: &usize| frags.get(*i).map_or(0.0, |f| f.top);
    items.sort_by(|a, b| top(a).total_cmp(&top(b)));
    let mut bands: Vec<Vec<usize>> = Vec::new();
    let mut reach = f32::MIN;
    for i in items {
        let Some(f) = frags.get(i) else { continue };
        match bands.last_mut() {
            Some(band) if f.top <= reach => band.push(i),
            _ => bands.push(vec![i]),
        }
        reach = reach.max(f.bottom);
    }
    bands
}

/// The lines of a block: fragments on one baseline, left to right.
fn lines(frags: &[Fragment], block: &[usize], frame: Frame, out: &mut Vec<Line>) {
    let mut parts: Vec<Fragment> = block
        .iter()
        .filter_map(|&i| frags.get(i))
        .copied()
        .collect();
    parts.sort_by(|a, b| {
        a.baseline
            .total_cmp(&b.baseline)
            .then(a.x0.total_cmp(&b.x0))
    });
    let first = out.len();
    for f in parts {
        // A raised or lowered fragment joins the line it overlaps.
        let joins = out
            .get(first..)
            .and_then(|ls| ls.last())
            .is_some_and(|l: &Line| (f.baseline - l.baseline).abs() <= 0.5 * l.size.max(f.size));
        match out.last_mut() {
            Some(line) if joins => {
                line.parts.push(f);
                line.x0 = line.x0.min(f.x0);
                line.x1 = line.x1.max(f.x1);
                if f.size > line.size {
                    (line.size, line.baseline) = (f.size, f.baseline);
                }
            }
            _ => out.push(Line {
                parts: vec![f],
                x0: f.x0,
                x1: f.x1,
                baseline: f.baseline,
                size: f.size,
                frame,
            }),
        }
    }
    for line in out.iter_mut().skip(first) {
        line.parts.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    }
}

/// Whether a font is bold, italic and fixed-pitch, by font index.
pub type Styles = [(bool, bool, bool)];

/// What paragraph building reads: the pages' characters and the fonts' styles.
struct Context<'a> {
    pages: &'a [PageText],
    styles: &'a Styles,
}

impl Context<'_> {
    fn chars(&self, f: &Fragment) -> &[Glyph] {
        self.pages
            .get(f.page)
            .and_then(|p| p.glyphs.get(f.start..f.end))
            .unwrap_or(&[])
    }

    fn is_bold(&self, g: &Glyph) -> bool {
        g.heavy || self.styles.get(usize::from(g.font)).is_some_and(|s| s.0)
    }

    /// Every character of the line is bold.
    fn bold_line(&self, line: &Line) -> bool {
        line.parts
            .iter()
            .flat_map(|f| self.chars(f))
            .filter(|g| g.ch != ' ')
            .all(|g| self.is_bold(g))
    }

    /// The line starts in a fixed-pitch font: code, kept line by line.
    fn fixed(&self, line: &Line) -> bool {
        let first = line.parts.first().and_then(|f| self.chars(f).first());
        first.is_some_and(|g| self.styles.get(usize::from(g.font)).is_some_and(|s| s.2))
    }

    /// The line holds a dot leader: five dots or more in a row.
    fn leader(&self, line: &Line) -> bool {
        let mut dots = 0;
        line.parts.iter().flat_map(|f| self.chars(f)).any(|g| {
            dots = if matches!(g.ch, '.' | '\u{2026}') {
                dots + 1
            } else {
                0
            };
            dots >= 5
        })
    }

    /// Width of a line's first word.
    fn first_word(&self, line: &Line) -> f32 {
        let Some(f) = line.parts.first() else {
            return 0.0;
        };
        self.chars(f)
            .iter()
            .take_while(|g| g.ch != ' ')
            .last()
            .map_or(0.0, |g| g.x + g.width - f.x0)
    }

    /// Whether `next` continues the paragraph of `lines`.
    fn continues(&self, lines: &[Line], next: &Line) -> bool {
        let Some(last) = lines.last() else {
            return false;
        };
        let size = last.size.max(next.size);
        if self.fixed(last) || self.fixed(next) {
            return false;
        }
        if !same(last.frame, next.frame)
            || last.parts.first().map(|f| f.page) != next.parts.first().map(|f| f.page)
        {
            return self.flows_on(last, next);
        }
        let pitch = next.baseline - last.baseline;
        if pitch <= 0.0 || pitch > 1.7 * size {
            return false;
        }
        if next.size > 1.15 * last.size || last.size > 1.15 * next.size {
            return false;
        }
        // Lines after the second keep the pitch of the first two.
        if let [.., before, _] = lines {
            let page = |l: &Line| l.parts.first().map(|f| f.page);
            if page(before) == page(last)
                && (pitch - (last.baseline - before.baseline)).abs() > 0.3 * size
            {
                return false;
            }
        }
        // A bullet or number set apart from the text starts a list item.
        if self
            .marker(next, 0.0, &[])
            .is_some_and(|m| m.gap >= 0.5 * next.size)
        {
            return false;
        }
        // Past the second line, a change of indent starts a paragraph; the
        // second may move either way, for a first-line or hanging indent.
        if lines.len() > 1 && (next.x0 - last.x0).abs() > 0.8 * size {
            return false;
        }
        // A line of fields apart, or ending in a dot leader, stands alone:
        // a contents entry, a form line.
        if fields(last) || self.leader(last) {
            return false;
        }
        // The line above ends short: the next one's first word would have fitted.
        if last.x1 + self.first_word(next) + 0.5 * size < last.frame.x1 {
            return false;
        }
        // A bold line, then plain text: a heading above its paragraph.
        !self.bold_line(last) || self.bold_line(next)
    }

    /// A paragraph that fills its last line in one column or page, without
    /// ending a sentence, goes on in the next if that starts in small letters.
    fn flows_on(&self, last: &Line, next: &Line) -> bool {
        let end = last
            .parts
            .last()
            .and_then(|f| self.chars(f).iter().rev().find(|g| g.ch != ' '));
        let start = next.parts.first().and_then(|f| self.chars(f).first());
        let (Some(end), Some(start)) = (end, start) else {
            return false;
        };
        last.x1 >= last.frame.x1 - 0.5 * last.size
            && !".!?:;\u{201D}\"".contains(end.ch)
            && start.ch.is_lowercase()
            && next.size <= 1.15 * last.size
            && last.size <= 1.15 * next.size
    }

    /// The runs of a paragraph's lines, with spaces between words and lines.
    fn runs(&self, lines: &[Line]) -> Vec<Run> {
        let mut runs: Vec<Run> = Vec::new();
        let mut previous: Option<&Glyph> = None;
        for (n, line) in lines.iter().enumerate() {
            for (k, f) in line.parts.iter().enumerate() {
                for (j, g) in self.chars(f).iter().enumerate() {
                    let Some(p) = previous else {
                        if g.ch != ' ' {
                            runs.push(self.style(g));
                            if let Some(run) = runs.last_mut() {
                                run.text.push(g.ch);
                            }
                            previous = Some(g);
                        }
                        continue;
                    };
                    if g.ch == ' ' && p.ch == ' ' {
                        continue;
                    }
                    let space = if n > 0 && k == 0 && j == 0 {
                        // A new line: a space, unless a hyphen (or a soft
                        // one) ends the line above, spaces aside, and a
                        // small letter starts this one.
                        let Some(run) = runs.last_mut() else {
                            continue;
                        };
                        run.text.truncate(run.text.trim_end_matches(' ').len());
                        if run.text.ends_with(['-', '\u{AD}']) && g.ch.is_lowercase() {
                            run.text.pop();
                            false
                        } else {
                            g.ch != ' '
                        }
                    } else {
                        p.ch != ' '
                            && g.ch != ' '
                            && g.x - (p.x + p.width) > 0.2 * g.size.min(p.size)
                    };
                    if space {
                        if let Some(run) = runs.last_mut() {
                            run.text.push(' ');
                        }
                    }
                    let style = self.style(g);
                    // A space takes the style of the text before it.
                    let same = runs.last().is_some_and(|r| {
                        g.ch == ' '
                            || (r.font, r.size, r.bold, r.italic, r.color)
                                == (
                                    style.font,
                                    style.size,
                                    style.bold,
                                    style.italic,
                                    style.color,
                                )
                    });
                    if !same {
                        runs.push(style);
                    }
                    if let Some(run) = runs.last_mut() {
                        run.text.push(g.ch);
                    }
                    previous = Some(g);
                }
            }
        }
        for run in &mut runs {
            run.text.retain(|c| c != '\u{AD}');
        }
        if let Some(run) = runs.last_mut() {
            let trimmed = run.text.trim_end().len();
            run.text.truncate(trimmed);
        }
        runs.retain(|r| !r.text.is_empty());
        runs
    }

    fn style(&self, g: &Glyph) -> Run {
        Run {
            text: String::new(),
            font: g.font,
            size: (g.size * 2.0).round() / 2.0,
            bold: self.is_bold(g),
            italic: self.styles.get(usize::from(g.font)).is_some_and(|s| s.1),
            color: g.color,
        }
    }

    /// The paragraph of `lines`; `last` is the page and baseline of the
    /// line above, for the space before. In a cell, the cell's frame is
    /// the text area, and no page break comes before.
    fn paragraph(
        &self,
        lines: &[Line],
        setups: &[Setup],
        last: &mut Option<(usize, f32)>,
        cell: bool,
    ) -> Option<Paragraph> {
        let (first, end) = (lines.first()?, lines.last()?);
        let page = first.parts.first().map_or(0, |f| f.page);
        let setup = setups.get(page).copied().unwrap_or(DEFAULT);
        // Columns and cells become the text width; the page's text area is
        // the margins.
        let (left, right) = if first.frame.column {
            (first.frame.x0, first.frame.x1)
        } else {
            (setup.left, setup.width - setup.right)
        };
        let size = median(lines.iter().map(|l| l.size).collect()).unwrap_or(first.size);
        let on_page: Vec<&Line> = lines
            .iter()
            .filter(|l| l.parts.first().map(|f| f.page) == Some(page))
            .collect();
        let pitches: Vec<f32> = on_page
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(b.baseline - a.baseline),
                _ => None,
            })
            .collect();
        let pitch = median(pitches).unwrap_or(0.0);
        let tolerance = 0.6 * size;
        let gap_left = |l: &Line| l.x0 - left;
        let gap_right = |l: &Line| right - l.x1;
        // Alignment and indents from the lines in the first column: a
        // paragraph running on into the next starts at another edge there.
        let here = lines
            .iter()
            .take_while(|l| {
                same(l.frame, first.frame) && l.parts.first().map(|f| f.page) == Some(page)
            })
            .count();
        let own = lines.get(..here.max(1)).unwrap_or(lines);
        let rest: &[Line] = own.get(1..).unwrap_or(&[]);
        let full = |l: &Line| gap_right(l) < tolerance;
        let align = if own
            .iter()
            .all(|l| (gap_left(l) - gap_right(l)).abs() < tolerance && gap_left(l) > tolerance)
        {
            Align::Center
        } else if own.iter().all(full) && right_aligned(own, left, right, tolerance) {
            // Before justified: flush-right lines are full too.
            Align::Right
        } else if own.len() > 1 && own.iter().take(own.len() - 1).all(full) {
            Align::Justify
        } else {
            Align::Left
        };
        let (indent, first_line) = match align {
            Align::Center | Align::Right => (0.0, 0.0),
            _ => {
                // The lines after the first set the indent; the first is
                // indented from it, or hangs out of it.
                let indent = match rest {
                    [] => gap_left(first),
                    _ => rest.iter().map(gap_left).fold(f32::MAX, f32::min),
                }
                .max(0.0);
                (indent, gap_left(first) - indent)
            }
        };
        let page_break = !cell && page > 0 && last.is_none_or(|(p, _)| p != page);
        let before = match *last {
            // From the paragraph above on the page; a column's top, which
            // lies above the end of the one before, gets none.
            Some((p, baseline)) if p == page && first.baseline > baseline => {
                let line = if pitch > 0.0 { pitch } else { 1.2 * size };
                (first.baseline - baseline - line).clamp(0.0, 400.0)
            }
            _ => 0.0,
        };
        *last = Some((end.parts.first().map_or(page, |f| f.page), end.baseline));
        let mut runs = self.runs(lines);
        // A contents entry: its dot leader becomes a tab to the page number.
        let tab = (lines.len() == 1 && self.leader(first) && leader_tab(&mut runs))
            .then_some(first.x1 - left);
        if runs.is_empty() {
            return None;
        }
        let marker = match align {
            Align::Left | Align::Justify if tab.is_none() => self.marker(first, left, rest),
            _ => None,
        };
        Some(Paragraph {
            runs,
            align,
            indent,
            first_line,
            before,
            line: pitch,
            heading: None,
            page_break,
            page,
            list: None,
            tab,
            size,
            marker,
        })
    }

    /// The table of a draft, its cells' lines made paragraphs.
    fn table(&self, d: Draft, setups: &[Setup], last: &mut Option<(usize, f32)>) -> Table {
        let setup = setups.get(d.page).copied().unwrap_or(DEFAULT);
        let page_break = d.page > 0 && last.is_none_or(|(p, _)| p != d.page);
        let before = match *last {
            Some((p, baseline)) if p == d.page && d.top > baseline => {
                (d.top - baseline - 3.0).clamp(0.0, 400.0)
            }
            _ => 0.0,
        };
        *last = Some(d.end);
        let cells = d
            .cells
            .into_iter()
            .map(|(grid, lines)| {
                let mut paragraphs = Vec::new();
                let mut above = None;
                let mut group: Vec<Line> = Vec::new();
                for line in lines {
                    if !group.is_empty() && !self.continues(&group, &line) {
                        paragraphs.extend(self.paragraph(
                            &std::mem::take(&mut group),
                            setups,
                            &mut above,
                            true,
                        ));
                    }
                    group.push(line);
                }
                paragraphs.extend(self.paragraph(&group, setups, &mut above, true));
                Cell {
                    r0: grid.r0,
                    c0: grid.c0,
                    r1: grid.r1,
                    c1: grid.c1,
                    borders: grid.borders,
                    fill: grid.fill,
                    paragraphs,
                }
            })
            .collect();
        Table {
            columns: d
                .xs
                .windows(2)
                .map(|w| match w {
                    [a, b] => b - a,
                    _ => 0.0,
                })
                .collect(),
            rows: d.heights,
            cells,
            header: d.header,
            indent: d.xs.first().map_or(0.0, |x| x - setup.left),
            margin: d.margin,
            page: d.page,
            page_break,
            before,
        }
    }

    /// The text of a draft's first row, when its cells are each one row.
    fn first_row(&self, d: &Draft) -> Option<String> {
        let row: Vec<&(GridCell, Vec<Line>)> = d.cells.iter().filter(|c| c.0.r0 == 0).collect();
        if row.iter().any(|c| c.0.r1 != 1) {
            return None;
        }
        let text: String = row
            .iter()
            .flat_map(|c| &c.1)
            .flat_map(|l| &l.parts)
            .flat_map(|f| self.chars(f))
            .map(|g| g.ch)
            .filter(|c| !c.is_whitespace())
            .collect();
        (!text.is_empty()).then_some(text)
    }

    /// Add a table; one that goes on from the table ending the page before,
    /// in the same columns, joins it, and a first row the same as that
    /// table's is its header, repeated on each page.
    fn push_table(&self, items: &mut Vec<Item>, d: Draft) {
        if let Some(Item::Table(prev)) = items.last_mut() {
            let fits = prev.end.0 + 1 == d.page
                && prev.xs.len() == d.xs.len()
                && prev.xs.iter().zip(&d.xs).all(|(a, b)| (a - b).abs() < 2.0);
            if fits {
                let rows = prev.heights.len();
                let repeated =
                    self.first_row(prev).is_some() && self.first_row(prev) == self.first_row(&d);
                let skip = usize::from(repeated);
                prev.header |= repeated;
                for (mut c, lines) in d.cells {
                    if c.r0 < skip {
                        continue;
                    }
                    c.r0 = c.r0 - skip + rows;
                    c.r1 = c.r1 - skip + rows;
                    prev.cells.push((c, lines));
                }
                prev.heights.extend(d.heights.into_iter().skip(skip));
                prev.end = d.end;
                return;
            }
        }
        items.push(Item::Table(d));
    }

    /// The bullet or number a paragraph starts with, apart from its text,
    /// which the lines after the first, if any, line up with.
    fn marker(&self, line: &Line, left: f32, rest: &[Line]) -> Option<Marker> {
        // A marker and the start of the text: the first few characters do.
        let glyphs: Vec<&Glyph> = line
            .parts
            .iter()
            .flat_map(|f| self.chars(f))
            .take(40)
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
        let token: String = glyphs.get(start..end)?.iter().map(|g| g.ch).collect();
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

fn same(a: Frame, b: Frame) -> bool {
    (a.x0 - b.x0).abs() < 1.0 && (a.x1 - b.x1).abs() < 1.0
}

/// The middle value; of two, the lower.
fn median(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len().saturating_sub(1) / 2).copied()
}

/// A page's content in reading order, before it becomes paragraphs.
enum Item {
    Line(Line),
    Table(Draft),
}

/// A table whose cells' lines aren't paragraphs yet.
struct Draft {
    page: usize,
    top: f32,
    /// The page its last row is on, and where that row ends.
    end: (usize, f32),
    xs: Vec<f32>,
    heights: Vec<f32>,
    cells: Vec<(GridCell, Vec<Line>)>,
    margin: f32,
    header: bool,
}

/// The blocks of `pages` in reading order, the setup of each page, and
/// the lists.
pub fn reflow(pages: &[PageText], styles: &Styles) -> Flow {
    let cx = Context { pages, styles };
    let mut items: Vec<Item> = Vec::new();
    let mut areas = Vec::with_capacity(pages.len());
    for (n, page) in pages.iter().enumerate() {
        let mut frags = fragments(n, &page.glyphs);
        let grids = if frags.len() > MAX_FRAGMENTS {
            Vec::new()
        } else {
            outer(table::grids(&page.rules, &page.fills))
        };
        frags = cut(&frags, &grids, &page.glyphs);
        let mut area = frags.iter().fold(
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
            |(a, b, c, d), f| (a.min(f.x0), b.max(f.x1), c.min(f.top), d.max(f.bottom)),
        );
        // Fragments in a table go to its cells; the rest are ordered.
        let mut owned: Vec<Vec<Vec<usize>>> = grids
            .iter()
            .map(|g| vec![Vec::new(); g.cells.len()])
            .collect();
        let mut rest: Vec<Fragment> = Vec::new();
        for (i, f) in frags.iter().enumerate() {
            let (x, y) = ((f.x0 + f.x1) / 2.0, f.baseline - 0.3 * f.size);
            let at = grids
                .iter()
                .enumerate()
                .find_map(|(k, g)| g.cell_at(x, y).map(|c| (k, c)));
            match at.and_then(|(k, c)| owned.get_mut(k).and_then(|o| o.get_mut(c))) {
                Some(cell) => cell.push(i),
                None => rest.push(*f),
            }
        }
        let mut drafts: Vec<Draft> = grids
            .into_iter()
            .zip(owned)
            .filter_map(|(grid, cells)| draft(&frags, n, grid, cells))
            .collect();
        for d in &drafts {
            let (x0, x1) = (
                d.xs.first().copied().unwrap_or(area.0),
                d.xs.last().copied().unwrap_or(area.1),
            );
            area = (
                area.0.min(x0),
                area.1.max(x1),
                area.2.min(d.top),
                area.3.max(d.end.1),
            );
        }
        areas.push((area.0 <= area.1).then_some(area));
        let frame = Frame {
            x0: area.0,
            x1: area.1,
            column: false,
        };
        let blocks = if rest.len() > MAX_FRAGMENTS {
            vec![((0..rest.len()).collect(), frame)]
        } else {
            xy_cut(&rest, frame)
        };
        // Tables go before the first block below their top.
        drafts.sort_by(|a, b| a.top.total_cmp(&b.top));
        let mut drafts = drafts.into_iter().peekable();
        let mut here: Vec<Item> = Vec::new();
        for (block, frame) in blocks {
            let top = block
                .iter()
                .filter_map(|&i| rest.get(i))
                .map(|f| f.top)
                .fold(f32::MAX, f32::min);
            while let Some(d) = drafts.next_if(|d| d.top < top) {
                here.push(Item::Table(d));
            }
            let mut lines_out = Vec::new();
            lines(&rest, &block, frame, &mut lines_out);
            here.extend(lines_out.into_iter().map(Item::Line));
        }
        here.extend(drafts.map(Item::Table));
        for item in borderless(&cx, here) {
            match item {
                Item::Table(d) => cx.push_table(&mut items, d),
                line => items.push(line),
            }
        }
    }
    let setups = setups(pages, &areas);
    // Paragraphs: runs of lines that continue each other; tables between.
    let mut blocks: Vec<Block> = Vec::new();
    let mut group: Vec<Line> = Vec::new();
    let mut last: Option<(usize, f32)> = None; // page and baseline of the last line
    for item in items {
        match item {
            Item::Line(line) => {
                if !group.is_empty() && !cx.continues(&group, &line) {
                    let p = cx.paragraph(&std::mem::take(&mut group), &setups, &mut last, false);
                    blocks.extend(p.map(Block::Paragraph));
                }
                group.push(line);
            }
            Item::Table(d) => {
                if !group.is_empty() {
                    let p = cx.paragraph(&std::mem::take(&mut group), &setups, &mut last, false);
                    blocks.extend(p.map(Block::Paragraph));
                }
                blocks.push(Block::Table(cx.table(d, &setups, &mut last)));
            }
        }
    }
    if !group.is_empty() {
        blocks.extend(
            cx.paragraph(&group, &setups, &mut last, false)
                .map(Block::Paragraph),
        );
    }
    let lists = lists(&mut blocks);
    headings(&mut blocks);
    Flow {
        setups,
        blocks,
        lists,
    }
}

/// Of overlapping grids, largest first, the outer one: a table drawn
/// inside a cell is read as that cell's text.
fn outer(grids: Vec<Grid>) -> Vec<Grid> {
    let mut kept: Vec<Grid> = Vec::new();
    for g in grids {
        let (a0, a1, b0, b1) = g.bounds();
        let overlaps = kept.iter().any(|k| {
            let (c0, c1, d0, d1) = k.bounds();
            a0 < c1 && c0 < a1 && b0 < d1 && d0 < b1
        });
        if !overlaps {
            kept.push(g);
        }
    }
    kept
}

/// Fragments split where a table's column boundary crosses them: text of
/// neighbouring cells can be close enough to make one.
fn cut(frags: &[Fragment], grids: &[Grid], glyphs: &[Glyph]) -> Vec<Fragment> {
    let mut out = Vec::with_capacity(frags.len());
    for f in frags {
        let y = f.baseline - 0.3 * f.size;
        let bounds: Vec<f32> = grids
            .iter()
            .filter(|g| {
                let (_, _, y0, y1) = g.bounds();
                y0 <= y && y <= y1
            })
            .flat_map(|g| g.xs.iter().copied())
            .filter(|&x| f.x0 + 0.5 < x && x < f.x1 - 0.5)
            .collect();
        if bounds.is_empty() {
            out.push(*f);
            continue;
        }
        let mut piece: Option<(usize, Fragment)> = None;
        for i in f.start..f.end {
            let Some(g) = glyphs.get(i) else { continue };
            let side = bounds.iter().filter(|&&b| g.x + g.width / 2.0 > b).count();
            match piece.as_mut() {
                Some((s, p)) if *s == side => {
                    p.end = i + 1;
                    if g.ch != ' ' {
                        p.x1 = p.x1.max(g.x + g.width);
                    }
                }
                _ => {
                    if g.ch == ' ' {
                        continue;
                    }
                    out.extend(piece.take().map(|(_, p)| p));
                    piece = Some((
                        side,
                        Fragment {
                            start: i,
                            end: i + 1,
                            x0: g.x,
                            x1: g.x + g.width,
                            ..*f
                        },
                    ));
                }
            }
        }
        out.extend(piece.map(|(_, p)| p));
    }
    out
}

/// A drawn table and the fragments in each of its cells; none without
/// text, as lines around nothing are a drawing.
fn draft(frags: &[Fragment], page: usize, grid: Grid, owned: Vec<Vec<usize>>) -> Option<Draft> {
    if owned.iter().all(Vec::is_empty) {
        return None;
    }
    let x = |i: usize| grid.xs.get(i).copied().unwrap_or(0.0);
    // From a cell's side to its text: the median over the cells.
    let insets: Vec<f32> = grid
        .cells
        .iter()
        .zip(&owned)
        .filter_map(|(c, items)| {
            items
                .iter()
                .filter_map(|&i| frags.get(i))
                .map(|f| f.x0 - x(c.c0))
                .reduce(f32::min)
        })
        .collect();
    let margin = median(insets).unwrap_or(5.4).clamp(0.0, 14.4);
    let (_, _, top, bottom) = grid.bounds();
    let cells = grid
        .cells
        .iter()
        .zip(owned)
        .map(|(c, items)| {
            let x0 = x(c.c0) + margin;
            let frame = Frame {
                x0,
                x1: (x(c.c1) - margin).max(x0),
                column: true,
            };
            let mut out = Vec::new();
            lines(frags, &items, frame, &mut out);
            (c.clone(), out)
        })
        .collect();
    let heights = grid
        .ys
        .windows(2)
        .map(|w| match w {
            [a, b] => b - a,
            _ => 0.0,
        })
        .collect();
    Some(Draft {
        page,
        top,
        end: (page, bottom),
        xs: grid.xs,
        heights,
        cells,
        margin,
        header: false,
    })
}

/// A line's cells: its parts, apart where they leave a gap wider than
/// fragments do on one baseline.
fn cells(line: &Line) -> Vec<Vec<Fragment>> {
    let mut out: Vec<Vec<Fragment>> = Vec::new();
    for f in &line.parts {
        let apart = out.last().and_then(|c| c.last()).is_none_or(|p| {
            let size = p.size.max(f.size);
            (p.baseline - f.baseline).abs() < 0.25 * size && f.x0 - p.x1 > FRAGMENT_GAP * size
        });
        match out.last_mut() {
            Some(cell) if !apart => cell.push(*f),
            _ => out.push(vec![*f]),
        }
    }
    out
}

fn extent(cell: &[Fragment]) -> (f32, f32) {
    cell.iter()
        .fold((f32::MAX, f32::MIN), |(a, b), f| (a.min(f.x0), b.max(f.x1)))
}

/// Runs of three lines or more, each of two cells or more, lined up in
/// the same columns, become tables without borders. Code and contents
/// lines stay lines.
fn borderless(cx: &Context, items: Vec<Item>) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len());
    let mut run: Vec<Line> = Vec::new();
    let flush = |run: &mut Vec<Line>, out: &mut Vec<Item>| match aligned(run) {
        Some(d) => {
            run.clear();
            out.push(Item::Table(d));
        }
        None => out.extend(run.drain(..).map(Item::Line)),
    };
    for item in items {
        let Item::Line(line) = item else {
            flush(&mut run, &mut out);
            out.push(item);
            continue;
        };
        let row = cells(&line).len() >= 2 && !cx.fixed(&line) && !cx.leader(&line);
        let follows = run.last().is_some_and(|l| {
            let pitch = line.baseline - l.baseline;
            same(l.frame, line.frame) && pitch > 0.0 && pitch <= 2.5 * l.size.max(line.size)
        });
        if row && follows {
            run.push(line);
            continue;
        }
        flush(&mut run, &mut out);
        if row {
            run.push(line);
        } else {
            out.push(Item::Line(line));
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The table `run` makes, if its lines are rows of cells lined up in two
/// columns or more: each cell in a column of its own, and each column's
/// cells aligned at their left, right or middle.
fn aligned(run: &[Line]) -> Option<Draft> {
    if run.len() < 3 {
        return None;
    }
    let rows: Vec<Vec<Vec<Fragment>>> = run.iter().map(cells).collect();
    let mut spans: Vec<(f32, f32)> = rows.iter().flatten().map(|c| extent(c)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut columns: Vec<(f32, f32)> = Vec::new();
    for (a, b) in spans {
        match columns.last_mut() {
            Some(c) if a <= c.1 => c.1 = c.1.max(b),
            _ => columns.push((a, b)),
        }
    }
    if columns.len() < 2 || columns.len() > 20 {
        return None;
    }
    let column = |c: &[Fragment]| {
        let (a, b) = extent(c);
        columns.iter().position(|k| k.0 <= a && b <= k.1)
    };
    let mut placed: Vec<Vec<(usize, Vec<Fragment>)>> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut here: Vec<(usize, Vec<Fragment>)> = Vec::new();
        for cell in row {
            let k = column(&cell)?;
            if here.iter().any(|h| h.0 == k) {
                return None;
            }
            here.push((k, cell));
        }
        placed.push(here);
    }
    let em = median(run.iter().map(|l| l.size).collect()).unwrap_or(10.0);
    for k in 0..columns.len() {
        let spans: Vec<(f32, f32)> = placed
            .iter()
            .flatten()
            .filter(|c| c.0 == k)
            .map(|c| extent(&c.1))
            .collect();
        let spread = |f: &dyn Fn(&(f32, f32)) -> f32| {
            let (lo, hi) = spans
                .iter()
                .map(f)
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            hi - lo <= 0.5 * em
        };
        if 2 * spans.len() < placed.len()
            || !(spread(&|s| s.0) || spread(&|s| s.1) || spread(&|s| (s.0 + s.1) / 2.0))
        {
            return None;
        }
    }
    // Cells start a margin before their column's text, at most half the
    // narrowest gap.
    let margin = columns
        .windows(2)
        .map(|w| match w {
            [a, b] => (b.0 - a.1) / 2.0,
            _ => 0.0,
        })
        .fold(5.4_f32, f32::min)
        .max(0.0);
    let mut xs: Vec<f32> = columns.iter().map(|c| c.0 - margin).collect();
    xs.push(columns.last().map_or(0.0, |c| c.1 + margin));
    let (first, end) = (run.first()?, run.last()?);
    let mut ys = vec![first.baseline - first.size];
    ys.extend(run.windows(2).map(|w| match w {
        [a, b] => (a.baseline + b.baseline) / 2.0,
        _ => 0.0,
    }));
    ys.push(end.baseline + 0.35 * end.size);
    let mut cells = Vec::new();
    for (r, (row, line)) in placed.into_iter().zip(run).enumerate() {
        let mut row = row;
        for k in 0..columns.len() {
            let parts = row
                .iter()
                .position(|c| c.0 == k)
                .map(|i| row.swap_remove(i).1);
            let x0 = xs.get(k).copied().unwrap_or(0.0) + margin;
            let frame = Frame {
                x0,
                x1: xs.get(k + 1).copied().unwrap_or(x0) - margin,
                column: true,
            };
            let lines = parts
                .map(|parts| {
                    let (x0, x1) = extent(&parts);
                    vec![Line {
                        parts,
                        x0,
                        x1,
                        frame,
                        ..line.clone()
                    }]
                })
                .unwrap_or_default();
            let grid = GridCell {
                r0: r,
                c0: k,
                r1: r + 1,
                c1: k + 1,
                borders: [None; 4],
                fill: None,
            };
            cells.push((grid, lines));
        }
    }
    let page = first.parts.first().map_or(0, |f| f.page);
    Some(Draft {
        page,
        top: ys.first().copied().unwrap_or(0.0),
        end: (page, ys.last().copied().unwrap_or(0.0)),
        heights: ys
            .windows(2)
            .map(|w| match w {
                [a, b] => b - a,
                _ => 0.0,
            })
            .collect(),
        xs,
        cells,
        margin,
        header: false,
    })
}

/// Letter size with one-inch margins: a page without text.
const DEFAULT: Setup = Setup {
    width: 612.0,
    height: 792.0,
    top: 72.0,
    right: 72.0,
    bottom: 72.0,
    left: 72.0,
};

/// A page size in tenths of a point: width, height.
type SizeKey = (i64, i64);

/// Each page's size, with the margins of the pages of that size: the
/// median of their text areas, so that one odd page doesn't set them,
/// and the bottom of the fullest, as a last page ends early.
fn setups(pages: &[PageText], areas: &[Option<(f32, f32, f32, f32)>]) -> Vec<Setup> {
    let key = |p: &PageText| {
        (
            (p.width * 10.0).round() as i64,
            (p.height * 10.0).round() as i64,
        )
    };
    // Each size once, with its pages' margins: left, right, top, bottom.
    let mut sizes: Vec<(SizeKey, [Vec<f32>; 4])> = Vec::new();
    for (page, area) in pages.iter().zip(areas) {
        let at = match sizes.iter().position(|s| s.0 == key(page)) {
            Some(at) => at,
            None => {
                sizes.push((key(page), Default::default()));
                sizes.len() - 1
            }
        };
        if let (Some((_, [l, r, t, b])), Some((x0, x1, top, bottom))) = (sizes.get_mut(at), area) {
            l.push(*x0);
            r.push(page.width - x1);
            t.push(*top);
            b.push(page.height - bottom);
        }
    }
    let margins: Vec<(SizeKey, [f32; 4])> = sizes
        .into_iter()
        .map(|(key, [l, r, t, b])| {
            let margin = |v: Vec<f32>| median(v).unwrap_or(72.0).max(0.0);
            let bottom = b.into_iter().reduce(f32::min).unwrap_or(72.0).max(0.0);
            (key, [margin(l), margin(r), margin(t), bottom])
        })
        .collect();
    pages
        .iter()
        .map(|page| {
            let [left, right, top, bottom] = margins
                .iter()
                .find(|m| m.0 == key(page))
                .map_or([72.0; 4], |m| m.1);
            // Medians of different pages can add up past the page: leave a
            // third of it for the text.
            let fit = |a: f32, b: f32, size: f32| {
                let room = (2.0 * size / 3.0).max(0.0);
                if a + b > room && a + b > 0.0 {
                    (a * room / (a + b), b * room / (a + b))
                } else {
                    (a, b)
                }
            };
            let (left, right) = fit(left, right, page.width);
            let (top, bottom) = fit(top, bottom, page.height);
            Setup {
                width: page.width,
                height: page.height,
                left,
                right,
                top,
                bottom,
            }
        })
        .collect()
}

/// Short paragraphs larger than the body text, or bold at its size,
/// become headings, levelled by size. Text in tables counts towards the
/// body size; only paragraphs outside tables and lists become headings.
fn headings(blocks: &mut [Block]) {
    // The body size: the one with the most characters.
    let mut sizes: Vec<(f32, usize)> = Vec::new();
    let mut count = |p: &Paragraph| {
        for run in &p.runs {
            let n = run.text.chars().count();
            match sizes.iter_mut().find(|(s, _)| *s == run.size) {
                Some(entry) => entry.1 += n,
                None => sizes.push((run.size, n)),
            }
        }
    };
    for block in blocks.iter() {
        match block {
            Block::Paragraph(p) => count(p),
            Block::Table(t) => t
                .cells
                .iter()
                .flat_map(|c| &c.paragraphs)
                .for_each(&mut count),
        }
    }
    let Some(body) = sizes.iter().max_by_key(|s| s.1).map(|s| s.0) else {
        return;
    };
    let is_heading = |p: &Paragraph| {
        let text: usize = p.runs.iter().map(|r| r.text.chars().count()).sum();
        let bold = p.runs.iter().all(|r| r.bold);
        let ends = p
            .runs
            .last()
            .is_some_and(|r| r.text.ends_with(['.', ',', ';']));
        p.list.is_none()
            && p.tab.is_none()
            && text <= 200
            && !ends
            && (p.size >= 1.15 * body || (bold && p.size >= 0.95 * body && text <= 120))
    };
    let key = |p: &Paragraph| ((p.size * 2.0).round() / 2.0, p.runs.iter().all(|r| r.bold));
    let mut levels: Vec<(f32, bool)> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) if is_heading(p) => Some(key(p)),
            _ => None,
        })
        .collect();
    // Larger first; at one size, bold first.
    levels.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    levels.dedup();
    for block in blocks.iter_mut() {
        if let Block::Paragraph(p) = block {
            if is_heading(p) {
                let rank = levels.iter().position(|l| *l == key(p)).unwrap_or(0);
                p.heading = Some((rank + 1).min(6) as u8);
            }
        }
    }
}

/// A list marker: a bullet, or a number, letter or Roman numeral followed
/// by `.` or `)`, or in parentheses. Gives its format, value and, for a
/// letter that is also a numeral, its value as one.
fn parse(token: &str) -> Option<(Format, u32, Option<u32>)> {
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

/// A dot leader in `runs`, with the spaces around it, made a tab.
fn leader_tab(runs: &mut [Run]) -> bool {
    for run in runs.iter_mut() {
        let chars: Vec<char> = run.text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let dots = chars
                .iter()
                .skip(i)
                .take_while(|c| matches!(c, '.' | '\u{2026}'))
                .count();
            if dots >= 5 {
                let before = chars
                    .iter()
                    .take(i)
                    .rev()
                    .take_while(|c| **c == ' ')
                    .count();
                let after = chars
                    .iter()
                    .skip(i + dots)
                    .take_while(|c| **c == ' ')
                    .count();
                let mut text: String = chars.iter().take(i - before).collect();
                text.push('\t');
                text.extend(chars.iter().skip(i + dots + after));
                run.text = text;
                return true;
            }
            i += dots.max(1);
        }
    }
    false
}

/// Paragraphs that start with a bullet or number become list items: those
/// of more lines that hang from their text, and those of one line next
/// to another item. Runs of items next to each other form lists, levelled
/// by where their markers stand; a list follows its numbers, and a format
/// or number that doesn't follow starts another.
fn lists(blocks: &mut [Block]) -> Vec<List> {
    let marked: Vec<bool> = blocks
        .iter()
        .map(|b| matches!(b, Block::Paragraph(p) if p.marker.is_some()))
        .collect();
    let at = |i: usize| marked.get(i).copied().unwrap_or(false);
    let items: Vec<bool> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| match b {
            Block::Paragraph(Paragraph {
                marker: Some(m), ..
            }) => !m.single || (i > 0 && at(i - 1)) || at(i + 1),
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
            Block::Paragraph(p) => p.marker.as_ref().map(|m| m.x),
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
            .filter(|&&l| l <= m.x + 4.0)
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

/// A line of fields apart: two parts on its baseline far apart, as in a
/// form or a table row. Raised or lowered parts (superscripts) don't count.
fn fields(line: &Line) -> bool {
    line.parts.windows(2).any(|w| match w {
        [a, b] => {
            let size = a.size.max(b.size);
            (a.baseline - b.baseline).abs() < 0.25 * size && b.x0 - a.x1 > FRAGMENT_GAP * size
        }
        _ => false,
    })
}

/// Lines flush right whose left ends vary, or one line in the right half.
fn right_aligned(lines: &[Line], left: f32, right: f32, tolerance: f32) -> bool {
    let (min, max) = lines
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), l| (a.min(l.x0), b.max(l.x0)));
    match lines {
        [line] => line.x0 > (left + right) / 2.0,
        _ => max - min > tolerance,
    }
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

    /// A page of lines `(x, baseline, text, size)` in font 0, each
    /// character half its size wide.
    fn page(lines: &[(f32, f32, &str, f32)]) -> PageText {
        let mut glyphs = Vec::new();
        for &(x, y, text, size) in lines {
            for (i, ch) in text.chars().enumerate() {
                glyphs.push(Glyph {
                    ch,
                    x: x + i as f32 * size / 2.0,
                    width: size / 2.0,
                    y,
                    size,
                    font: 0,
                    color: [0, 0, 0],
                    heavy: false,
                });
            }
        }
        PageText {
            width: 612.0,
            height: 792.0,
            glyphs,
            ..PageText::default()
        }
    }

    fn text(p: &Paragraph) -> String {
        p.runs.iter().map(|r| r.text.as_str()).collect()
    }

    fn reflowed(pages: &[PageText]) -> Vec<Paragraph> {
        reflow(pages, &[(false, false, false)])
            .blocks
            .into_iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                Block::Table(_) => None,
            })
            .collect()
    }

    /// 40 characters: 220 points at 11 pt.
    const FULL: &str = "aaaa bbbb cccc dddd eeee ffff gggg hhhh";

    #[test]
    fn reads_columns_one_after_the_other() {
        let mut lines = vec![(
            72.0,
            72.0,
            "Above the columns, full width of the page here",
            11.0,
        )];
        for (n, y) in [100.0, 113.0, 126.0].into_iter().enumerate() {
            lines.push((72.0, y, ["left one", "left two", "left three"][n], 11.0));
            lines.push((320.0, y, ["right one", "right two", "right three"][n], 11.0));
        }
        let ps = reflowed(&[page(&lines)]);
        let all: Vec<String> = ps.iter().map(text).collect();
        assert_eq!(
            all,
            [
                "Above the columns, full width of the page here",
                // A full column line that ends no sentence goes on in the next.
                "left one left two left three right one",
                "right two right three",
            ]
        );
    }

    #[test]
    fn joins_lines_and_keeps_a_hanging_indent() {
        let ps = reflowed(&[page(&[
            (
                72.0,
                100.0,
                "1.  aaaa bbbb cccc dddd eeee ffff gggg h",
                11.0,
            ),
            (94.0, 113.0, "aaaa bbbb cccc dddd eeee ffff gggg hh", 11.0),
            (94.0, 126.0, "end.", 11.0),
            (72.0, 139.0, "2.  next", 11.0),
        ])]);
        assert_eq!(ps.len(), 2, "{ps:?}");
        // A numbered list: the numbers become Word's.
        assert_eq!(
            text(&ps[0]),
            "aaaa bbbb cccc dddd eeee ffff gggg h aaaa bbbb cccc dddd eeee ffff gggg hh end."
        );
        assert_eq!(text(&ps[1]), "next");
        assert_eq!((ps[0].list, ps[1].list), (Some((1, 0)), Some((1, 0))));
        assert_eq!((ps[0].indent, ps[0].first_line), (22.0, -22.0));
        assert_eq!(ps[0].align, Align::Justify);
    }

    #[test]
    fn joins_a_word_hyphenated_at_a_line_end() {
        let ps = reflowed(&[page(&[
            (
                72.0,
                100.0,
                "aaaa bbbb cccc dddd eeee ffff gggg exam-",
                11.0,
            ),
            (
                72.0,
                113.0,
                "ple and a aaaa bbbb cccc dddd eeee well-",
                11.0,
            ),
            (72.0, 126.0, "Known name", 11.0),
        ])]);
        assert_eq!(text(&ps[0]), "aaaa bbbb cccc dddd eeee ffff gggg example and a aaaa bbbb cccc dddd eeee well- Known name");
    }

    #[test]
    fn a_short_line_or_a_wider_gap_ends_a_paragraph() {
        let ps = reflowed(&[page(&[
            (72.0, 100.0, FULL, 11.0),
            (72.0, 113.0, "short.", 11.0),
            (72.0, 126.0, FULL, 11.0),
            (72.0, 160.0, FULL, 11.0),
        ])]);
        assert_eq!(ps.len(), 3);
        assert!(ps[2].before > 15.0, "{}", ps[2].before);
        assert_eq!(ps[0].line, 13.0);
    }

    #[test]
    fn levels_headings_by_size_and_centres_a_title() {
        let ps = reflowed(&[page(&[
            // Centred over the text area, 72 to 292.
            (157.0, 80.0, "Title", 20.0),
            (72.0, 120.0, "Part", 15.0),
            (72.0, 140.0, FULL, 11.0),
            (72.0, 153.0, "end of it.", 11.0),
        ])]);
        let levels: Vec<Option<u8>> = ps.iter().map(|p| p.heading).collect();
        assert_eq!(levels, [Some(1), Some(2), None]);
        assert_eq!(ps[0].align, Align::Center);
    }

    #[test]
    fn continues_a_paragraph_on_the_next_page() {
        let first = page(&[(72.0, 100.0, FULL, 11.0), (72.0, 113.0, FULL, 11.0)]);
        let second = page(&[
            (72.0, 72.0, "goes on here.", 11.0),
            (72.0, 100.0, "New one.", 11.0),
        ]);
        let ps = reflowed(&[first, second]);
        assert_eq!(ps.len(), 2);
        assert!(text(&ps[0]).ends_with("hhhh goes on here."));
        assert!(
            !ps[1].page_break,
            "page 2 starts with the paragraph carried over"
        );
    }

    #[test]
    fn keeps_a_line_with_a_superscript_in_its_paragraph() {
        let mut lines = page(&[
            (72.0, 100.0, FULL, 11.0),
            (72.0, 113.0, "aaaa bbbb cccc dddd eeee ffff gggg", 11.0),
            (72.0, 126.0, "end.", 11.0),
        ]);
        // A note mark raised after the second line's words, then the rest.
        for (i, ch) in "1".chars().enumerate() {
            lines.glyphs.push(Glyph {
                ch,
                x: 72.0 + 34.0 * 5.5 + i as f32 * 3.0,
                width: 3.0,
                y: 109.0,
                size: 6.0,
                font: 0,
                color: [0, 0, 0],
                heavy: false,
            });
        }
        lines
            .glyphs
            .extend(page(&[(72.0 + 35.0 * 5.5, 113.0, " hhh", 11.0)]).glyphs);
        let ps = reflowed(&[lines]);
        assert_eq!(ps.len(), 1, "{ps:?}");
    }

    #[test]
    fn joins_soft_hyphens_and_hyphens_before_a_space() {
        let ps = reflowed(&[page(&[
            (
                72.0,
                100.0,
                "aaaa bbbb cccc dddd eeee ffff gggg exam\u{AD}",
                11.0,
            ),
            (72.0, 113.0, "ple and aaaa bbbb cccc dddd eeee well- ", 11.0),
            (72.0, 126.0, "known.", 11.0),
        ])]);
        assert_eq!(
            text(&ps[0]),
            "aaaa bbbb cccc dddd eeee ffff gggg example and aaaa bbbb cccc dddd eeee wellknown."
        );
    }

    #[test]
    fn aligns_flush_right_lines_right() {
        let ps = reflowed(&[page(&[
            (72.0, 80.0, FULL, 11.0),
            (215.0, 100.0, "aaaa bbbb cccc", 11.0),
            (237.0, 113.0, "aaaa bbbb", 11.0),
        ])]);
        assert_eq!(ps[1].align, Align::Right, "{ps:?}");
    }

    #[test]
    fn keeps_margins_inside_the_page() {
        let pages = [
            page(&[(400.0, 100.0, "right", 11.0)]),
            page(&[(72.0, 100.0, "left", 11.0)]),
            page(&[(400.0, 100.0, "x", 11.0)]),
        ];
        for s in reflow(&pages, &[(false, false, false)]).setups {
            assert!(s.left + s.right <= 2.0 * s.width / 3.0 + 0.01, "{s:?}");
        }
    }

    fn flow(pages: &[PageText]) -> Flow {
        reflow(pages, &[(false, false, false)])
    }

    #[test]
    fn reads_rows_lined_up_in_columns_as_a_table() {
        let mut lines = vec![(72.0, 80.0, "Above the table.", 11.0)];
        for (n, y) in [100.0, 114.0, 128.0, 142.0].into_iter().enumerate() {
            let name = ["Name", "Apples", "Pears", "Plums"][n];
            let count = ["Count", "12", "7", "130"][n];
            lines.push((72.0, y, name, 11.0));
            // Numbers flush right at 260.
            lines.push((260.0 - count.len() as f32 * 5.5, y, count, 11.0));
            lines.push((320.0, y, ["Note", "ripe", "hard", "sour"][n], 11.0));
        }
        lines.push((72.0, 170.0, "Below the table.", 11.0));
        let f = flow(&[page(&lines)]);
        let [Block::Paragraph(above), Block::Table(t), Block::Paragraph(below)] = &f.blocks[..]
        else {
            panic!("{:?}", f.blocks);
        };
        assert_eq!(
            (text(above), text(below)),
            ("Above the table.".into(), "Below the table.".into())
        );
        assert_eq!((t.columns.len(), t.rows.len(), t.cells.len()), (3, 4, 12));
        let cell = |r: usize, c: usize| {
            let cell = t.cells.iter().find(|x| x.r0 == r && x.c0 == c).unwrap();
            cell.paragraphs.iter().map(text).collect::<String>()
        };
        assert_eq!(
            (cell(0, 0), cell(3, 1), cell(2, 2)),
            ("Name".into(), "130".into(), "hard".into())
        );
        assert!(t.cells.iter().all(|c| c.borders == [None; 4]));
    }

    #[test]
    fn leaves_text_that_does_not_line_up() {
        // Two rows only, then rows whose second parts start anywhere.
        let mut lines = Vec::new();
        for (n, y) in [100.0, 114.0].into_iter().enumerate() {
            lines.push((72.0, y, "Key", 11.0));
            lines.push((200.0, y, ["one", "two"][n], 11.0));
        }
        for (n, y) in [160.0, 174.0, 188.0].into_iter().enumerate() {
            lines.push((72.0, y, "Label", 11.0));
            lines.push((150.0 + 40.0 * n as f32, y, "value", 11.0));
        }
        let f = flow(&[page(&lines)]);
        assert!(
            f.blocks.iter().all(|b| matches!(b, Block::Paragraph(_))),
            "{:?}",
            f.blocks
        );
    }

    #[test]
    fn numbers_lists_by_level_and_starts_one_for_a_new_format() {
        let f = flow(&[page(&[
            (72.0, 100.0, "1.  first", 11.0),
            (72.0, 114.0, "2.  second", 11.0),
            (94.0, 128.0, "a)  inner", 11.0),
            (94.0, 142.0, "b)  inner", 11.0),
            (72.0, 156.0, "3.  third", 11.0),
            (72.0, 170.0, "\u{2022}   dot", 11.0),
            (72.0, 200.0, "Plain text.", 11.0),
            (72.0, 230.0, "4.  alone", 11.0),
            (72.0, 260.0, "Plain again.", 11.0),
        ])]);
        let ps: Vec<&Paragraph> = f.paragraphs();
        let lists: Vec<Option<(usize, u8)>> = ps.iter().map(|p| p.list).collect();
        assert_eq!(
            lists,
            [
                Some((1, 0)),
                Some((1, 0)),
                Some((1, 1)),
                Some((1, 1)),
                Some((1, 0)),
                Some((2, 0)),
                None,
                None,
                None
            ]
        );
        assert_eq!(text(ps[0]), "first");
        assert_eq!(text(ps[7]), "4. alone");
        let decimal = Format::Number(Numbering::Decimal, Punct::Dot);
        let letter = Format::Number(Numbering::LowerLetter, Punct::Paren);
        assert_eq!(
            f.lists,
            [
                vec![Some((decimal, 1)), Some((letter, 1))],
                vec![Some((Format::Bullet('\u{2022}'), 1))]
            ]
        );
        assert_eq!(
            (ps[2].indent - ps[0].indent, ps[2].first_line),
            (22.0, -22.0)
        );
    }

    #[test]
    fn reads_markers() {
        let roman = |n| Format::Number(Numbering::LowerRoman, n);
        assert_eq!(parse("iv."), Some((roman(Punct::Dot), 4, None)));
        assert_eq!(
            parse("(c)"),
            Some((
                Format::Number(Numbering::LowerLetter, Punct::Parens),
                3,
                Some(100)
            ))
        );
        assert_eq!(
            parse("12)"),
            Some((Format::Number(Numbering::Decimal, Punct::Paren), 12, None))
        );
        assert_eq!(
            parse("\u{F0B7}"),
            Some((Format::Bullet('\u{2022}'), 1, None))
        );
        for not in ["iiii.", "vx.", "1.2.", "(3.", "ab.", "1", "Mr."] {
            assert_eq!(parse(not), None, "{not}");
        }
    }

    #[test]
    fn makes_a_dot_leader_a_right_tab() {
        let f = flow(&[page(&[(72.0, 100.0, "Chapter 1 ........ 3", 11.0)])]);
        let [Block::Paragraph(p)] = &f.blocks[..] else {
            panic!()
        };
        assert_eq!(text(p), "Chapter 1\t3");
        assert_eq!(p.tab, Some(72.0 + 20.0 * 5.5 - f.setups[0].left));
    }
}
