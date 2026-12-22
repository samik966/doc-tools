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
//!    or bold short paragraphs become headings.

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
    /// Its dominant size, for heading levels.
    size: f32,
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

/// The widest gap between the intervals `spans`, and where it starts.
fn widest_gap(mut spans: Vec<(f32, f32)>) -> Option<(f32, f32)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reach = spans.first()?.1;
    let mut best: Option<(f32, f32)> = None;
    for &(start, end) in spans.iter().skip(1) {
        if start > reach && best.is_none_or(|b| start - reach > b.0) {
            best = Some((start - reach, (reach + start) / 2.0));
        }
        reach = reach.max(end);
    }
    best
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
        let gutter = widest_gap(items.iter().filter_map(get).map(|f| (f.x0, f.x1)).collect())
            .filter(|g| g.0 >= GUTTER * em);
        // Columns hold prose: on each side, most lines fill it. Short
        // entries either side of a gap are a list or a table, read by rows.
        let vertical = gutter.filter(|&(_, at)| {
            let (left, right): (Vec<usize>, Vec<usize>) = items
                .iter()
                .partition(|&&i| get(&i).is_some_and(|f| f.x1 <= at));
            prose(frags, left) && prose(frags, right)
        });
        let horizontal = widest_gap(
            items
                .iter()
                .filter_map(get)
                .map(|f| (f.top, f.bottom))
                .collect(),
        );
        match (vertical, horizontal) {
            // A gutter wins over a gap between lines no wider than it.
            (Some((v, at)), h) if h.is_none_or(|h| v >= h.0) => {
                let (left, right): (Vec<usize>, Vec<usize>) = items
                    .iter()
                    .partition(|&&i| get(&i).is_some_and(|f| f.x1 <= at));
                let extent = |part: &[usize]| {
                    let (x0, x1) = part
                        .iter()
                        .filter_map(get)
                        .fold((f32::MAX, f32::MIN), |(a, b), f| (a.min(f.x0), b.max(f.x1)));
                    Frame {
                        x0,
                        x1,
                        column: true,
                    }
                };
                let (l, r) = (extent(&left), extent(&right));
                stack.push((right, r));
                stack.push((left, l));
            }
            (None, Some(gap)) => {
                // Cut at every gap between lines at once when no band has a
                // gutter: a single column. Otherwise one cut at the widest,
                // so that columns below stay whole.
                let bands = bands(frags, items);
                let columns = gutter.is_none()
                    && bands.iter().any(|band| {
                        widest_gap(band.iter().filter_map(get).map(|f| (f.x0, f.x1)).collect())
                            .is_some_and(|g| g.0 >= GUTTER * em)
                    });
                if columns {
                    let at = gap.1;
                    let (above, below): (Vec<usize>, Vec<usize>) = bands
                        .into_iter()
                        .flatten()
                        .partition(|&i| get(&i).is_some_and(|f| f.bottom <= at));
                    stack.push((below, frame));
                    stack.push((above, frame));
                } else {
                    // Regions come off the stack in reading order: these
                    // bands are next.
                    out.extend(bands.into_iter().map(|band| (band, frame)));
                }
            }
            (_, Some((_, at))) => {
                let (above, below): (Vec<usize>, Vec<usize>) = items
                    .iter()
                    .partition(|&&i| get(&i).is_some_and(|f| f.bottom <= at));
                stack.push((below, frame));
                stack.push((above, frame));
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
        // Past the second line, a change of indent starts a paragraph; the
        // second may move either way, for a first-line or hanging indent.
        if lines.len() > 1 && (next.x0 - last.x0).abs() > 0.8 * size {
            return false;
        }
        // A line of fields apart, or ending in a dot leader, stands alone:
        // a contents entry, a form line.
        if last.parts.len() > 1 || self.leader(last) {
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
                        // A new line: a space, unless a hyphen ends the line
                        // above and a small letter starts this one.
                        if p.ch == '-' && g.ch.is_lowercase() {
                            if let Some(run) = runs.last_mut() {
                                run.text.pop();
                            }
                            false
                        } else {
                            p.ch != ' '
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
}

fn same(a: Frame, b: Frame) -> bool {
    (a.x0 - b.x0).abs() < 1.0 && (a.x1 - b.x1).abs() < 1.0
}

/// The middle value; of two, the lower.
fn median(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len().saturating_sub(1) / 2).copied()
}

/// The paragraphs of `pages` in reading order, and the setup of each page.
pub fn reflow(pages: &[PageText], styles: &Styles) -> (Vec<Setup>, Vec<Paragraph>) {
    let cx = Context { pages, styles };
    // Lines of every page, in reading order.
    let mut all: Vec<Line> = Vec::new();
    let mut areas = Vec::with_capacity(pages.len());
    for (n, page) in pages.iter().enumerate() {
        let frags = fragments(n, &page.glyphs);
        let (x0, x1, top, bottom) = frags.iter().fold(
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
            |(a, b, c, d), f| (a.min(f.x0), b.max(f.x1), c.min(f.top), d.max(f.bottom)),
        );
        areas.push((!frags.is_empty()).then_some((x0, x1, top, bottom)));
        let area = Frame {
            x0,
            x1,
            column: false,
        };
        let blocks = if frags.len() > MAX_FRAGMENTS {
            vec![((0..frags.len()).collect(), area)]
        } else {
            xy_cut(&frags, area)
        };
        for (block, frame) in blocks {
            lines(&frags, &block, frame, &mut all);
        }
    }
    let setups = setups(pages, &areas);
    // Paragraphs: runs of lines that continue each other.
    let mut groups: Vec<Vec<Line>> = Vec::new();
    for line in all {
        match groups.last_mut() {
            Some(group) if cx.continues(group, &line) => group.push(line),
            _ => groups.push(vec![line]),
        }
    }
    let mut paragraphs: Vec<Paragraph> = Vec::with_capacity(groups.len());
    let mut last: Option<(usize, f32)> = None; // page and baseline of the last line
    for lines in &groups {
        let (Some(first), Some(end)) = (lines.first(), lines.last()) else {
            continue;
        };
        let page = first.parts.first().map_or(0, |f| f.page);
        let setup = setups.get(page).copied().unwrap_or(DEFAULT);
        // Columns become the text width; the page's text area is the margins.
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
        let rest: &[Line] = lines.get(1..).unwrap_or(&[]);
        let full = |l: &Line| gap_right(l) < tolerance;
        let align = if lines
            .iter()
            .all(|l| (gap_left(l) - gap_right(l)).abs() < tolerance && gap_left(l) > tolerance)
        {
            Align::Center
        } else if lines.len() > 1 && lines.iter().take(lines.len() - 1).all(full) {
            Align::Justify
        } else if lines.iter().all(full) && right_aligned(lines, left, right, tolerance) {
            Align::Right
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
        let page_break = page > 0 && last.is_none_or(|(p, _)| p != page);
        let before = match last {
            // From the paragraph above on the page; a column's top, which
            // lies above the end of the one before, gets none.
            Some((p, baseline)) if p == page && first.baseline > baseline => {
                let line = if pitch > 0.0 { pitch } else { 1.2 * size };
                (first.baseline - baseline - line).clamp(0.0, 400.0)
            }
            _ => 0.0,
        };
        last = Some((end.parts.first().map_or(page, |f| f.page), end.baseline));
        let runs = cx.runs(lines);
        if runs.is_empty() {
            continue;
        }
        paragraphs.push(Paragraph {
            runs,
            align,
            indent,
            first_line,
            before,
            line: pitch,
            heading: None,
            page_break,
            page,
            size,
        });
    }
    headings(&mut paragraphs);
    (setups, paragraphs)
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

/// Each page's size, with the margins of the pages of that size: the
/// median of their text areas, so that one odd page doesn't set them,
/// and the bottom of the fullest, as a last page ends early.
fn setups(pages: &[PageText], areas: &[Option<(f32, f32, f32, f32)>]) -> Vec<Setup> {
    let size = |p: &PageText| ((p.width * 10.0).round(), (p.height * 10.0).round());
    pages
        .iter()
        .map(|page| {
            let alike = pages
                .iter()
                .zip(areas)
                .filter_map(|(p, a)| (size(p) == size(page)).then_some(*a).flatten());
            let (mut l, mut r, mut t, mut b) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for (x0, x1, top, bottom) in alike {
                l.push(x0);
                r.push(page.width - x1);
                t.push(top);
                b.push(page.height - bottom);
            }
            let margin = |v: Vec<f32>| median(v).unwrap_or(72.0).max(0.0);
            Setup {
                width: page.width,
                height: page.height,
                left: margin(l),
                right: margin(r),
                top: margin(t),
                bottom: b.into_iter().reduce(f32::min).unwrap_or(72.0).max(0.0),
            }
        })
        .collect()
}

/// Short paragraphs larger than the body text, or bold at its size,
/// become headings, levelled by size.
fn headings(paragraphs: &mut [Paragraph]) {
    // The body size: the one with the most characters.
    let mut sizes: Vec<(f32, usize)> = Vec::new();
    for p in paragraphs.iter() {
        for run in &p.runs {
            let n = run.text.chars().count();
            match sizes.iter_mut().find(|(s, _)| *s == run.size) {
                Some(entry) => entry.1 += n,
                None => sizes.push((run.size, n)),
            }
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
        text <= 200
            && !ends
            && (p.size >= 1.15 * body || (bold && p.size >= 0.95 * body && text <= 120))
    };
    let mut levels: Vec<(f32, bool)> = paragraphs
        .iter()
        .filter(|p| is_heading(p))
        .map(|p| ((p.size * 2.0).round() / 2.0, p.runs.iter().all(|r| r.bold)))
        .collect();
    // Larger first; at one size, bold first.
    levels.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    levels.dedup();
    for p in paragraphs.iter_mut() {
        if is_heading(p) {
            let key = ((p.size * 2.0).round() / 2.0, p.runs.iter().all(|r| r.bold));
            let rank = levels.iter().position(|l| *l == key).unwrap_or(0);
            p.heading = Some((rank + 1).min(6) as u8);
        }
    }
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
        reflow(pages, &[(false, false, false)]).1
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
        assert_eq!(
            text(&ps[0]),
            "1. aaaa bbbb cccc dddd eeee ffff gggg h aaaa bbbb cccc dddd eeee ffff gggg hh end."
        );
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
}
