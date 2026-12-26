//! Tables in the flow: drawn grids and the fragments in their cells,
//! tables found from text lined up in columns, and tables that go on over
//! a page break joined into one.

use super::*;
use crate::table::Grid;
use crate::text::Glyph;

/// A page's content in reading order, before it becomes paragraphs.
pub(super) enum Item {
    Line(Line),
    Table(Draft),
    Picture(Pic),
}

/// A table whose cells' lines aren't paragraphs yet.
pub(super) struct Draft {
    pub(super) page: usize,
    pub(super) top: f32,
    /// The page its last row is on, and where that row ends.
    pub(super) end: (usize, f32),
    pub(super) xs: Vec<f32>,
    pub(super) heights: Vec<f32>,
    /// Each cell, with its lines and pictures.
    pub(super) cells: Vec<(GridCell, Vec<Line>, Vec<Pic>)>,
    pub(super) margin: f32,
    pub(super) header: bool,
    /// Its first row's text, once a table on the next page is joined on.
    pub(super) first: Option<Option<String>>,
}

impl Draft {
    /// Take picture `p`, centred at `x`, `y`, into the cell it lies in.
    pub(super) fn take(&mut self, p: Pic, x: f32, y: f32) -> bool {
        if p.page != self.page {
            return false;
        }
        let c = self.xs.partition_point(|&v| v <= x);
        let mut bottom = self.top;
        let r = self.heights.iter().position(|h| {
            bottom += h;
            y < bottom
        });
        let (Some(c), Some(r)) = (c.checked_sub(1), r) else {
            return false;
        };
        if y < self.top || c + 1 >= self.xs.len() {
            return false;
        }
        match self
            .cells
            .iter_mut()
            .find(|cell| cell.0.r0 <= r && r < cell.0.r1 && cell.0.c0 <= c && c < cell.0.c1)
        {
            Some(cell) => {
                cell.2.push(p);
                true
            }
            None => false,
        }
    }
}

/// Of overlapping grids, largest first, the outer one: a table drawn
/// inside a cell is read as that cell's text.
pub(super) fn outer(grids: Vec<Grid>) -> Vec<Grid> {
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
pub(super) fn cut(frags: &[Fragment], grids: &[Grid], glyphs: &[Glyph]) -> Vec<Fragment> {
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
pub(super) fn draft(
    frags: &[Fragment],
    page: usize,
    grid: Grid,
    owned: Vec<Vec<usize>>,
) -> Option<Draft> {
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
            // Held until the document's tables are made: most cells hold a line.
            out.shrink_to_fit();
            (c.clone(), out, Vec::new())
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
        first: None,
    })
}

/// A line's cells: its parts, apart where they leave a gap wider than
/// fragments do on one baseline.
pub(super) fn cells(line: &Line) -> Vec<Vec<Fragment>> {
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
/// the same columns, become tables without borders. Code, contents and
/// list lines stay lines.
pub(super) fn borderless(cx: &Context, items: Vec<Item>) -> Vec<Item> {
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
        // List items with their text set well apart stay lines too.
        let row = cells(&line).len() >= 2
            && !cx.fixed(&line)
            && !cx.leader(&line)
            && cx.marker(&line, 0.0, &[]).is_none();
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
                        baseline: line.baseline,
                        size: line.size,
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
            cells.push((grid, lines, Vec::new()));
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
        first: None,
    })
}

impl Context<'_> {
    /// The table of a draft, its cells' lines made paragraphs.
    pub(super) fn table(
        &self,
        d: Draft,
        setups: &[Setup],
        last: &mut Option<(usize, f32)>,
    ) -> Table {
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
            .map(|(grid, lines, pics)| {
                let mut paragraphs = Vec::new();
                let mut above = None;
                let mut group: Vec<Line> = Vec::new();
                // Pictures above the cell's text go first, the rest last.
                let x = |i: usize| d.xs.get(i).copied().unwrap_or(0.0);
                let room = (x(grid.c0) + d.margin, x(grid.c1) - d.margin, f32::MAX);
                let text_top = lines.first().map_or(f32::MAX, |l| l.baseline);
                let (above_text, below): (Vec<Pic>, Vec<Pic>) =
                    pics.into_iter().partition(|p| p.top < text_top);
                for p in above_text {
                    paragraphs.extend(self.figure(&[p], room, &mut above, true));
                }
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
                for p in below {
                    paragraphs.extend(self.figure(&[p], room, &mut above, true));
                }
                // Most cells hold one paragraph; a growing list keeps room for four.
                paragraphs.shrink_to_fit();
                Cell { grid, paragraphs }
            })
            .collect::<Vec<_>>();
        // Collected in place of the draft's larger cells: their room is kept.
        let mut cells = cells;
        cells.shrink_to_fit();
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
        let row: Vec<&(GridCell, Vec<Line>, Vec<Pic>)> =
            d.cells.iter().filter(|c| c.0.r0 == 0).collect();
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
    pub(super) fn push_table(&self, items: &mut Vec<Item>, d: Draft) {
        if let Some(Item::Table(prev)) = items.last_mut() {
            let fits = prev.end.0 + 1 == d.page
                && prev.xs.len() == d.xs.len()
                && prev.xs.iter().zip(&d.xs).all(|(a, b)| (a - b).abs() < 2.0);
            if fits {
                let rows = prev.heights.len();
                if prev.first.is_none() {
                    prev.first = Some(self.first_row(prev));
                }
                let first = prev.first.as_ref().and_then(Option::as_ref);
                let repeated = first.is_some() && first == self.first_row(&d).as_ref();
                let skip = usize::from(repeated);
                prev.header |= repeated;
                for (mut c, lines, pics) in d.cells {
                    if c.r0 < skip {
                        continue;
                    }
                    c.r0 = c.r0 - skip + rows;
                    c.r1 = c.r1 - skip + rows;
                    prev.cells.push((c, lines, pics));
                }
                prev.heights.extend(d.heights.into_iter().skip(skip));
                prev.end = d.end;
                return;
            }
        }
        items.push(Item::Table(d));
    }
}
