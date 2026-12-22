//! Headers and footers: text and pictures at the top or bottom of most
//! pages, the same in the same place, become the document's header and
//! footer, and leave the body. Numbers among them that count the pages
//! become page number fields.

use super::*;
use crate::text::Picture;
use std::collections::HashMap;

/// A field Word fills in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The page's number.
    Page,
    /// The number of pages.
    Pages,
}

/// Part of a header or footer line.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Text(Run),
    /// A field, with the text it shows in the PDF.
    Field(Run, Field),
    Figure(Figure),
}

/// A header or footer line: what stands at its left, middle and right.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarginLine {
    pub left: Vec<Piece>,
    pub center: Vec<Piece>,
    pub right: Vec<Piece>,
}

/// A header or footer.
#[derive(Debug, Clone, PartialEq)]
pub struct Margin {
    pub lines: Vec<MarginLine>,
    /// The first page's, when it has its own.
    pub first: Option<Vec<MarginLine>>,
    /// Even pages', when they differ from odd pages'.
    pub even: Option<Vec<MarginLine>>,
    /// From the page's edge to the nearest line, in points.
    pub distance: f32,
    /// The text area's width, for the middle and right tab stops.
    pub width: f32,
}

/// The document's header and footer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Margins {
    pub header: Option<Margin>,
    pub footer: Option<Margin>,
    /// The number of the first page, when page numbers don't start at 1.
    pub start: Option<u32>,
}

/// What a header or footer holds, as found on a page.
#[derive(Debug, Clone)]
enum Element {
    /// A fragment, and for each number in it the field it is, if any.
    Text(Fragment, Vec<Option<Field>>),
    Picture(Picture),
}

impl Element {
    fn span(&self) -> (f32, f32, f32, f32) {
        match self {
            Element::Text(f, _) => (f.x0, f.x1, f.top, f.bottom),
            Element::Picture(p) => (p.x0, p.x1, p.y0, p.y1),
        }
    }
}

/// A band's elements on the page that shows the most of them, on the
/// first page, and, when even pages differ, on the even page that shows
/// the most of theirs. Pages count from 1 here, as printed.
struct Band {
    page: usize,
    elements: Vec<Element>,
    first: Vec<Element>,
    even: Option<Vec<Element>>,
}

/// Headers and footers found: what leaves each page's body, and the
/// bands, top and bottom.
pub(super) struct Found {
    pub(super) frags: Vec<Vec<bool>>,
    pub(super) pics: Vec<Vec<bool>>,
    bands: [Option<Band>; 2],
    start: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Text(usize),
    Picture(usize),
}

/// One page's candidate for a header or footer element.
struct Entry {
    page: usize,
    kind: Kind,
    /// Baseline or top, left and right.
    y: f32,
    x0: f32,
    x1: f32,
    text: String,
}

/// `elements` by one of their span's ends, through the one sort of
/// `(f32, usize)` pairs, which the crate needs only once.
fn in_order<E: std::borrow::Borrow<Element>>(
    elements: &[E],
    end: fn((f32, f32, f32, f32)) -> f32,
) -> impl Iterator<Item = &Element> {
    let mut order: Vec<(f32, usize)> = elements
        .iter()
        .map(|e| end(e.borrow().span()))
        .zip(0..)
        .collect();
    order.sort_by(by_first);
    order
        .into_iter()
        .filter_map(move |(_, i)| elements.get(i).map(|e| e.borrow()))
}

/// Orders pairs by their first, a single comparator for every such sort.
fn by_first(a: &(f32, usize), b: &(f32, usize)) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0)
}

/// An entry kept, with its numbers' fields, and the side of the page
/// spread it is on (0 for odd pages, 1 for even) when only on one.
type Kept = (Entry, Vec<Option<Field>>, Option<usize>);

/// Elements of a band on a page at most: more is body text.
const MAX_BAND: usize = 16;

/// The pages' headers and footers: per band, the elements found on at
/// least three in five pages, and two, lined up within 4 pt on every
/// page, or on every odd and every even page; or found on three in five
/// of the odd pages, or of the even ones, and on no others, lined up and
/// at one height.
pub(super) fn find(
    cx: &Context,
    frags: &[Vec<Fragment>],
    pages: &[PageText],
    read: &mut dyn FnMut(usize) -> bool,
) -> Found {
    let mut found = Found {
        frags: frags.iter().map(|f| vec![false; f.len()]).collect(),
        pics: pages
            .iter()
            .map(|p| vec![false; p.pictures.len()])
            .collect(),
        bands: [None, None],
        start: None,
    };
    let n = pages.len();
    if n < 2 {
        return found;
    }
    let need = (3 * n).div_ceil(5).max(2);
    // Groups in the order first seen, so the output doesn't vary from run
    // to run, and their index by band and key.
    // With whether they are pictures.
    let mut groups: Vec<(usize, bool, Vec<Entry>)> = Vec::new();
    let mut index: HashMap<(usize, String), usize> = HashMap::new();
    for (p, (page, fs)) in pages.iter().zip(frags).enumerate() {
        for (band, members) in bands(page, fs).into_iter().enumerate() {
            for kind in members {
                let entry = match kind {
                    Kind::Text(i) => {
                        let Some(f) = fs.get(i) else { continue };
                        let text: String = cx.chars(f).iter().map(|g| g.ch).collect();
                        Entry {
                            page: p,
                            kind,
                            y: f.baseline,
                            x0: f.x0,
                            x1: f.x1,
                            text,
                        }
                    }
                    Kind::Picture(i) => {
                        let Some(q) = page.pictures.get(i) else {
                            continue;
                        };
                        Entry {
                            page: p,
                            kind,
                            y: q.y0,
                            x0: q.x0,
                            x1: q.x1,
                            text: String::new(),
                        }
                    }
                };
                let key = match kind {
                    Kind::Text(_) => normal(&entry.text),
                    Kind::Picture(i) => {
                        let image = page.pictures.get(i).map_or(0, |q| q.image);
                        format!("\u{1}{image}")
                    }
                };
                if key.is_empty() {
                    continue;
                }
                let picture = matches!(kind, Kind::Picture(_));
                let i = *index.entry((band, key)).or_insert_with(|| {
                    groups.push((band, picture, Vec::new()));
                    groups.len() - 1
                });
                if let Some((_, _, list)) = groups.get_mut(i) {
                    if list.last().is_none_or(|e| e.page != p) {
                        list.push(entry);
                    }
                }
            }
        }
    }
    let mut kept: [Vec<Kept>; 2] = [Vec::new(), Vec::new()];
    for (band, picture, entries) in groups {
        let side = if entries.len() >= need && placed(&entries, false) {
            None
        } else {
            // Only on odd pages (index 0, 2, …) or only on even ones.
            let parity = entries.first().map_or(0, |e| e.page % 2);
            let of_side = n.div_ceil(2) - parity * (n % 2);
            let need = (3 * of_side).div_ceil(5).max(2);
            let alike = entries.iter().all(|e| e.page % 2 == parity);
            if !(alike && entries.len() >= need && placed(&entries, true)) {
                continue;
            }
            Some(parity)
        };
        let fields = if picture {
            // A picture Word can't show is no part of a header.
            let image = entries.first().and_then(|e| match e.kind {
                Kind::Picture(i) => Some(pages.get(e.page)?.pictures.get(i)?.image),
                Kind::Text(_) => None,
            });
            if !image.is_some_and(&mut *read) {
                continue;
            }
            Vec::new()
        } else {
            match fields(&entries, n, &mut found.start) {
                Some(f) => f,
                None => continue,
            }
        };
        for e in &entries {
            let mask = match e.kind {
                Kind::Text(i) => found.frags.get_mut(e.page).and_then(|m| m.get_mut(i)),
                Kind::Picture(i) => found.pics.get_mut(e.page).and_then(|m| m.get_mut(i)),
            };
            if let Some(m) = mask {
                *m = true;
            }
        }
        if let Some(k) = kept.get_mut(band) {
            k.extend(entries.into_iter().map(|e| (e, fields.clone(), side)));
        }
    }
    for (band, entries) in kept.into_iter().enumerate() {
        if entries.is_empty() {
            continue;
        }
        let mut count = vec![0usize; n];
        for (e, _, _) in &entries {
            if let Some(c) = count.get_mut(e.page) {
                *c += 1;
            }
        }
        let sided = entries.iter().any(|e| e.2.is_some());
        // The page of `parity` (any, when `None`) that shows the most.
        let most = |parity: Option<usize>| {
            (0..n)
                .filter(|p| parity.is_none_or(|q| p % 2 == q))
                .max_by_key(|&p| (count.get(p).copied(), std::cmp::Reverse(p)))
        };
        // Word gives even-numbered pages the even variant: with the first
        // page numbered `start`, those are the pages of index parity `odd`.
        let odd = usize::from(found.start.unwrap_or(1) % 2 == 1);
        let Some(page) = most(sided.then_some(1 - odd)) else {
            continue;
        };
        let on = |p: usize| -> Vec<Element> {
            entries
                .iter()
                .filter(|(e, _, _)| e.page == p)
                .filter_map(|(e, fields, _)| match e.kind {
                    Kind::Text(i) => {
                        let f = frags.get(p)?.get(i)?;
                        Some(Element::Text(*f, fields.clone()))
                    }
                    Kind::Picture(i) => Some(Element::Picture(*pages.get(p)?.pictures.get(i)?)),
                })
                .collect()
        };
        if let Some(slot) = found.bands.get_mut(band) {
            *slot = Some(Band {
                page,
                elements: on(page),
                first: on(0),
                even: sided.then(|| most(Some(odd)).map(on).unwrap_or_default()),
            });
        }
    }
    found
}

/// The candidates of a page's top and bottom bands: the first and last
/// clusters of what it shows, set apart from the rest by more than most
/// of a line, within the top and bottom 15 % of the page.
fn bands(page: &PageText, frags: &[Fragment]) -> [Vec<Kind>; 2] {
    let items: Vec<(f32, f32, f32, Kind)> = frags
        .iter()
        .enumerate()
        .map(|(i, f)| (f.top, f.bottom, f.size, Kind::Text(i)))
        .chain(
            page.pictures
                .iter()
                .enumerate()
                .map(|(i, p)| (p.y0, p.y1, 10.0, Kind::Picture(i))),
        )
        .collect();
    let mut order: Vec<(f32, usize)> = items.iter().map(|it| it.0).zip(0..).collect();
    order.sort_by(by_first);
    let items: Vec<(f32, f32, f32, Kind)> = order
        .iter()
        .filter_map(|&(_, i)| items.get(i).copied())
        .collect();
    // Clusters, as ranges of `items`, with their top and bottom.
    let mut clusters: Vec<(usize, usize, f32, f32)> = Vec::new();
    let mut size = 0.0_f32;
    for (i, &(top, bottom, s, _)) in items.iter().enumerate() {
        match clusters.last_mut() {
            Some(c) if top <= c.3 + 0.8 * size.max(s) => {
                c.1 = i + 1;
                c.3 = c.3.max(bottom);
            }
            _ => clusters.push((i, i + 1, top, bottom)),
        }
        size = s;
    }
    let mut out = [Vec::new(), Vec::new()];
    if clusters.len() < 2 {
        return out;
    }
    let take = |c: Option<&(usize, usize, f32, f32)>| -> Option<Vec<Kind>> {
        let &(a, b, _, _) = c?;
        let members = items.get(a..b)?;
        (members.len() <= MAX_BAND).then(|| members.iter().map(|m| m.3).collect())
    };
    if let Some(top) = clusters.first().filter(|c| c.3 <= 0.15 * page.height) {
        out[0] = take(Some(top)).unwrap_or_default();
    }
    if let Some(bottom) = clusters.last().filter(|c| c.2 >= 0.85 * page.height) {
        out[1] = take(Some(bottom)).unwrap_or_default();
    }
    out
}

/// Text as it is compared across pages: spaces collapsed, digits alike.
fn normal(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        // A run of digits is one '#', so "Page 9" and "Page 10" match.
        let mut digits = false;
        for c in word.chars() {
            if !(c.is_ascii_digit() && digits) {
                out.push(if c.is_ascii_digit() { '#' } else { c });
            }
            digits = c.is_ascii_digit();
        }
    }
    out
}

/// The entries line up, or alternate between two places by odd and even
/// pages: their left ends, right ends or middles within 4 pt, and, when
/// `level`, their baselines. Otherwise their height may vary, as it does
/// between page styles with other margins.
fn placed(entries: &[Entry], level: bool) -> bool {
    let fits = |es: &[&Entry]| {
        let spread = |v: &dyn Fn(&Entry) -> f32| {
            let (lo, hi) = es
                .iter()
                .map(|e| v(e))
                .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
            es.is_empty() || hi - lo <= 4.0
        };
        (!level || spread(&|e| e.y))
            && (spread(&|e| e.x0) || spread(&|e| e.x1) || spread(&|e| (e.x0 + e.x1) / 2.0))
    };
    let all: Vec<&Entry> = entries.iter().collect();
    let (odd, even): (Vec<&Entry>, Vec<&Entry>) = entries.iter().partition(|e| e.page % 2 == 0);
    fits(&all) || (fits(&odd) && fits(&even))
}

/// The numbers in an element's text, each up to six digits.
fn numbers(text: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    let mut digits = String::new();
    for c in text.chars().chain([' ']) {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if !digits.is_empty() {
            if digits.len() > 6 {
                return None;
            }
            out.push(digits.parse().ok()?);
            digits.clear();
        }
    }
    Some(out)
}

/// What each number of a group's elements is: the same on every page, the
/// page's number (counted from `start`, which all groups share), or the
/// number of pages. `None` when a number is none of these, as a chapter's
/// is in a running head.
fn fields(entries: &[Entry], n: usize, start: &mut Option<u32>) -> Option<Vec<Option<Field>>> {
    let values: Vec<(usize, Vec<u32>)> = entries
        .iter()
        .map(|e| Some((e.page, numbers(&e.text)?)))
        .collect::<Option<_>>()?;
    let count = values.first()?.1.len();
    if values.iter().any(|v| v.1.len() != count) {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    // Written to `start` only once the whole group is accepted.
    let mut found = *start;
    for k in 0..count {
        let at: Vec<(usize, u32)> = values
            .iter()
            .filter_map(|(p, v)| Some((*p, *v.get(k)?)))
            .collect();
        let first = at.first()?.1;
        if at.iter().all(|&(_, v)| v as usize == n) && at.len() > 1 {
            out.push(Some(Field::Pages));
        } else if at.iter().all(|&(_, v)| v == first) {
            out.push(None);
        } else {
            let offset = i64::from(first) - at.first()?.0 as i64;
            if offset < 0 || at.iter().any(|&(p, v)| i64::from(v) - p as i64 != offset) {
                return None;
            }
            let offset = offset as u32;
            if found.is_some_and(|s| s != offset) {
                return None;
            }
            found = Some(offset);
            out.push(Some(Field::Page));
        }
    }
    // A fixed number counts the pages only beside the page's own number,
    // as in "Page 3 of 9": alone, as in "Version 2", it is text.
    if !out.contains(&Some(Field::Page)) {
        for f in &mut out {
            if *f == Some(Field::Pages) {
                *f = None;
            }
        }
    }
    *start = found;
    Some(out)
}

impl Context<'_> {
    /// The header and footer of what `find` found, laid out against the
    /// text area of the page each was found on.
    pub(super) fn margins(&self, found: &Found, setups: &[Setup]) -> Margins {
        let mut out = Margins {
            // Word counts from 1; the PDF's first page has `start`.
            start: found.start.filter(|&s| s != 1),
            ..Margins::default()
        };
        let title = found
            .bands
            .iter()
            .flatten()
            .any(|b| b.first.len() != b.elements.len());
        let sided = found.bands.iter().flatten().any(|b| b.even.is_some());
        for (i, band) in found.bands.iter().enumerate() {
            let Some(band) = band else { continue };
            let setup = setups.get(band.page).copied().unwrap_or(DEFAULT);
            // From every variant: one of them can be empty.
            let spans: Vec<(f32, f32, f32, f32)> = band
                .elements
                .iter()
                .chain(band.even.iter().flatten())
                .chain(&band.first)
                .map(Element::span)
                .collect();
            let distance = if i == 0 {
                spans.iter().map(|s| s.2).fold(f32::MAX, f32::min)
            } else {
                setup.height - spans.iter().map(|s| s.3).fold(f32::MIN, f32::max)
            };
            let distance = if spans.is_empty() { 36.0 } else { distance };
            let margin = Margin {
                lines: self.margin_lines(&band.elements, &setup),
                first: title.then(|| self.margin_lines(&band.first, &setup)),
                // Once even pages have their own, every band needs one.
                even: sided.then(|| {
                    self.margin_lines(band.even.as_ref().unwrap_or(&band.elements), &setup)
                }),
                distance: distance.max(0.0),
                width: setup.width - setup.left - setup.right,
            };
            if i == 0 {
                out.header = Some(margin);
            } else {
                out.footer = Some(margin);
            }
        }
        // A band only the first page lacks still needs its empty first.
        if title {
            for m in [&mut out.header, &mut out.footer].into_iter().flatten() {
                m.first.get_or_insert_with(Vec::new);
            }
        }
        out
    }

    fn margin_lines(&self, elements: &[Element], setup: &Setup) -> Vec<MarginLine> {
        let (left, right) = (setup.left, setup.width - setup.right);
        let mut lines: Vec<(f32, Vec<&Element>)> = Vec::new();
        for e in in_order(elements, |s| s.2) {
            let (_, _, top, bottom) = e.span();
            match lines.last_mut() {
                Some((end, line)) if top < *end => {
                    *end = end.max(bottom);
                    line.push(e);
                }
                _ => lines.push((bottom, vec![e])),
            }
        }
        lines
            .into_iter()
            .map(|(_, line)| {
                let mut out = MarginLine::default();
                for e in in_order(&line, |s| s.0) {
                    let (x0, x1, top, bottom) = e.span();
                    let middle = (x0 + x1) / 2.0;
                    let slot = if (middle - (left + right) / 2.0).abs() < 0.1 * (right - left) {
                        &mut out.center
                    } else if middle > (left + right) / 2.0 {
                        &mut out.right
                    } else {
                        &mut out.left
                    };
                    match e {
                        Element::Text(f, fields) => slot.extend(self.pieces(f, fields)),
                        Element::Picture(p) => {
                            let scale = 1.0_f32.min((right - left).max(1.0) / (x1 - x0).max(1.0));
                            slot.push(Piece::Figure(Figure {
                                image: p.image,
                                view: p.view,
                                width: (x1 - x0) * scale,
                                height: (bottom - top) * scale,
                            }));
                        }
                    }
                }
                out
            })
            .collect()
    }

    /// A fragment's runs, its numbers that are fields split out.
    fn pieces(&self, f: &Fragment, fields: &[Option<Field>]) -> Vec<Piece> {
        let line = Line {
            parts: vec![*f],
            x0: f.x0,
            x1: f.x1,
            baseline: f.baseline,
            size: f.size,
            frame: Frame {
                x0: f.x0,
                x1: f.x1,
                column: false,
            },
        };
        let mut out = Vec::new();
        let mut k = 0;
        for run in self.runs(&[line]) {
            let run = Run { link: 0, ..run };
            let mut text = String::new();
            let mut chars = run.text.chars().peekable();
            while let Some(c) = chars.next() {
                if !c.is_ascii_digit() {
                    text.push(c);
                    continue;
                }
                let mut number = String::from(c);
                while let Some(d) = chars.next_if(char::is_ascii_digit) {
                    number.push(d);
                }
                match fields.get(k).copied().flatten() {
                    Some(field) => {
                        if !text.is_empty() {
                            out.push(Piece::Text(Run {
                                text: std::mem::take(&mut text),
                                ..run.clone()
                            }));
                        }
                        out.push(Piece::Field(
                            Run {
                                text: number,
                                ..run.clone()
                            },
                            field,
                        ));
                    }
                    None => text.push_str(&number),
                }
                k += 1;
            }
            if !text.is_empty() {
                out.push(Piece::Text(Run { text, ..run }));
            }
        }
        out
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

    fn entry(page: usize, text: &str, x0: f32) -> Entry {
        Entry {
            page,
            kind: Kind::Text(0),
            y: 760.0,
            x0,
            x1: x0 + 20.0,
            text: text.to_string(),
        }
    }

    #[test]
    fn tells_page_numbers_from_page_counts_and_fixed_numbers() {
        let es: Vec<Entry> = (0..3)
            .map(|p| entry(p, &format!("Page {} of 3, 2024", p + 1), 300.0))
            .collect();
        let mut start = None;
        assert_eq!(
            fields(&es, 3, &mut start),
            Some(vec![Some(Field::Page), Some(Field::Pages), None])
        );
        assert_eq!(start, Some(1));
        // A chapter number that doesn't follow the pages isn't a field.
        let es = [
            entry(0, "Chapter 1", 0.0),
            entry(1, "Chapter 1", 0.0),
            entry(2, "Chapter 4", 0.0),
        ];
        assert_eq!(fields(&es, 3, &mut None), None);
    }

    #[test]
    fn places_numbers_that_alternate_sides() {
        let es: Vec<Entry> = (0..4)
            .map(|p| entry(p, "#", if p % 2 == 0 { 500.0 } else { 72.0 }))
            .collect();
        assert!(placed(&es, true));
        let es = [
            entry(0, "#", 500.0),
            entry(1, "#", 72.0),
            entry(2, "#", 300.0),
        ];
        assert!(!placed(&es, false));
    }

    #[test]
    fn matches_numbers_of_any_length() {
        assert_eq!(normal("Page 9"), normal("Page 10"));
        assert_eq!(normal("Page  1 of 12"), "Page # of #");
    }

    #[test]
    fn keeps_the_start_of_a_group_rejected() {
        // The second number follows the pages, the first doesn't.
        let es = [
            entry(0, "Chapter 1 page 5", 0.0),
            entry(1, "Chapter 2 page 6", 0.0),
            entry(2, "Chapter 2 page 7", 0.0),
        ];
        let mut start = None;
        assert_eq!(fields(&es, 3, &mut start), None);
        assert_eq!(start, None);
        // A fixed number equal to the page count, alone, is text.
        let es: Vec<Entry> = (0..2).map(|p| entry(p, "Version 2", 0.0)).collect();
        assert_eq!(fields(&es, 2, &mut start), Some(vec![None]));
    }

    #[test]
    fn lets_height_vary_only_across_most_pages() {
        let mut es: Vec<Entry> = (0..3).map(|p| entry(p, "Report", 72.0)).collect();
        es[2].y = 700.0;
        assert!(placed(&es, false));
        assert!(!placed(&es, true));
    }
}
