//! Tables: columns from the grid, rows as tall as their tallest cell,
//! rows split across pages and header rows repeated, as Word does.

use super::{
    draw_flow, measure_blocks, push_rect, Cursor, FieldValues, Fonts, Layout, Pager, Piece, Rect,
};
use crate::model::{Align, Border, Cell, PageSetup, RowHeight, Sides, Table, VAlign};
use std::ops::Range;

/// A table measured for the width it is laid out in.
pub(super) struct Grid<'a> {
    rows: Vec<GridRow>,
    /// Cells in row order: those starting in row `r` are
    /// `cells[starts[r]..starts[r + 1]]`.
    cells: Vec<GridCell<'a>>,
    starts: Vec<usize>,
    /// Leading rows repeated at the top of each page the table continues on.
    header: usize,
}

struct GridRow {
    height: f32,
    /// Moved to the next page rather than split, unless taller than a page.
    whole: bool,
    /// Its height is fixed: content past it is cut off.
    exact: bool,
}

/// A cell with its place in the grid and its measured content.
struct GridCell<'a> {
    cell: &'a Cell,
    /// First row and rows covered.
    row: usize,
    rows: usize,
    x: f32,
    width: f32,
    /// Space around the content: the padding, and half of the top and
    /// bottom borders, which are centred on the edges.
    pad: Sides<f32>,
    /// The content area, as a page's text area.
    setup: PageSetup,
    pieces: Vec<Piece<'a>>,
    /// Content height with the padding.
    height: f32,
}

/// Where boxes go in a page's rects: fills under everything drawn since
/// the table started on the page, borders on top.
#[derive(Clone, Copy)]
struct Under(usize);

impl<'a> Grid<'a> {
    /// Measure `table` in the text area of `setup`.
    pub(super) fn measure(
        fonts: &Fonts,
        layout: &mut Layout,
        setup: PageSetup,
        table: &'a Table,
        values: FieldValues,
    ) -> Grid<'a> {
        let total: f32 = table.columns.iter().sum();
        let avail = setup.width - setup.left - setup.right;
        let left = setup.left
            + match table.align {
                Align::Center => (avail - total) / 2.0,
                Align::Right => avail - total,
                Align::Left | Align::Justify => table.indent,
            };
        // Left edge of each grid column, and of the end of the last.
        let mut edges = Vec::with_capacity(table.columns.len() + 1);
        let mut x = left;
        edges.push(x);
        for width in &table.columns {
            x += width;
            edges.push(x);
        }
        let edge = |column: usize| edges.get(column).or(edges.last()).copied().unwrap_or(left);

        let count = table.rows.len();
        let mut cells = Vec::new();
        let mut starts = Vec::with_capacity(count + 1);
        for (r, row) in table.rows.iter().enumerate() {
            starts.push(cells.len());
            for cell in &row.cells {
                let (x0, x1) = (edge(cell.column), edge(cell.column + cell.span.max(1)));
                let half = |b: Option<Border>| b.map_or(0.0, |b| b.width / 2.0);
                let pad = Sides {
                    top: cell.padding.top + half(cell.borders.top),
                    bottom: cell.padding.bottom + half(cell.borders.bottom),
                    ..cell.padding
                };
                let content_left = x0 + pad.left;
                let content_right = (x1 - pad.right).max(content_left + 1.0);
                let cell_setup = PageSetup {
                    left: content_left,
                    right: setup.width - content_right,
                    ..setup
                };
                let pieces = measure_blocks(fonts, layout, cell_setup, &cell.blocks, values);
                let height = pad.top + pieces.iter().map(Piece::height).sum::<f32>() + pad.bottom;
                cells.push(GridCell {
                    cell,
                    row: r,
                    rows: cell.rows.clamp(1, count - r),
                    x: x0,
                    width: x1 - x0,
                    pad,
                    setup: cell_setup,
                    pieces,
                    height,
                });
            }
        }
        starts.push(cells.len());
        let mut rows: Vec<GridRow> = table
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let range =
                    starts.get(r).copied().unwrap_or(0)..starts.get(r + 1).copied().unwrap_or(0);
                let tallest = cells
                    .get(range)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|g| g.rows == 1)
                    .map(|g| g.height)
                    .fold(0.0, f32::max);
                match row.height {
                    RowHeight::Auto => GridRow {
                        height: tallest,
                        whole: row.cant_split,
                        exact: false,
                    },
                    RowHeight::AtLeast(h) => GridRow {
                        height: tallest.max(h),
                        whole: row.cant_split,
                        exact: false,
                    },
                    RowHeight::Exact(h) => GridRow {
                        height: h,
                        whole: true,
                        exact: true,
                    },
                }
            })
            .collect();
        // A merged cell taller than its rows stretches the last of them.
        for g in cells.iter().filter(|g| g.rows > 1) {
            let span = g.row..g.row + g.rows;
            let have: f32 = rows
                .get(span.clone())
                .unwrap_or(&[])
                .iter()
                .map(|r| r.height)
                .sum();
            if let Some(last) = rows.get_mut(span.end - 1).filter(|r| !r.exact) {
                last.height += (g.height - have).max(0.0);
            }
        }
        let header = table.rows.iter().take_while(|r| r.header).count();
        Grid {
            header: if header < count { header } else { 0 },
            rows,
            cells,
            starts,
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.rows.iter().map(|r| r.height).sum()
    }

    /// Height of the rows that must start on the same page as the first.
    pub(super) fn first_rows(&self) -> f32 {
        self.rows_height(0..self.group_end(0))
    }

    fn rows_height(&self, rows: Range<usize>) -> f32 {
        self.rows
            .get(rows)
            .unwrap_or(&[])
            .iter()
            .map(|r| r.height)
            .sum()
    }

    /// The cells that start in `rows`.
    fn cells_in(&self, rows: Range<usize>) -> &[GridCell<'a>] {
        let at = |r: usize| self.starts.get(r).copied().unwrap_or(0);
        self.cells.get(at(rows.start)..at(rows.end)).unwrap_or(&[])
    }

    /// The end of the rows kept together with row `start`: the rows its
    /// vertical merges span, and the header rows with the first row after
    /// them, so that a header never ends a page alone.
    fn group_end(&self, start: usize) -> usize {
        let mut end = start + 1;
        if start < self.header {
            end = self.header + 1;
        }
        let mut row = start;
        while row < end.min(self.rows.len()) {
            for g in self.cells_in(row..row + 1) {
                end = end.max(g.row + g.rows);
            }
            row += 1;
        }
        end.min(self.rows.len())
    }

    /// The footnotes referred to from paragraphs in `rows`.
    fn notes(&self, rows: Range<usize>) -> Vec<usize> {
        let mut notes = Vec::new();
        for g in self.cells_in(rows) {
            for piece in &g.pieces {
                if let Piece::Paragraph(m) = piece {
                    notes.extend(m.notes.iter().map(|&(_, n)| n));
                }
            }
        }
        notes
    }

    /// Draw the whole table from `top`, as content that doesn't break.
    pub(super) fn draw(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        top: f32,
        marks: bool,
    ) {
        let under = Under(rects_len(pager));
        self.draw_rows(pager, fonts, layout, 0..self.rows.len(), top, marks, under);
    }

    /// Place the table in the body from the pager's position: rows that
    /// don't fit split across pages or move to the next, below the header
    /// rows repeated there.
    pub(super) fn place(&self, pager: &mut Pager, fonts: &Fonts, layout: &mut Layout) {
        // Nothing but repeated header rows on the page yet.
        let mut fresh = pager.empty;
        let mut under = Under(rects_len(pager));
        let mut start = 0;
        while start < self.rows.len() {
            let end = self.group_end(start);
            let height = self.rows_height(start..end);
            // As for a line: room below for the start of the rows' notes.
            let (need, _) =
                pager.note_room(self.notes(start..end).into_iter(), pager.notes_fresh());
            if pager.y + height + need > pager.limit() + 0.01 {
                let splits = end == start + 1 && self.rows.get(start).is_some_and(|r| !r.whole);
                // On a fresh page even a row kept whole, or the first row of
                // a group, splits: no page would hold it.
                if (splits || fresh)
                    && self.split_row(pager, fonts, layout, start, fresh, &mut under)
                {
                    start += 1;
                    fresh = false;
                    continue;
                }
                if !fresh {
                    under = self.continue_on_new_page(pager, fonts, layout, start);
                    fresh = true;
                    continue;
                }
            }
            self.draw_rows(pager, fonts, layout, start..end, pager.y, true, under);
            pager.y += height;
            pager.empty = false;
            pager.commit_notes(pager.y);
            fresh = false;
            start = end;
        }
    }

    /// Start a new page and draw the header rows on it, unless the table
    /// is still in them. Returns where the page's boxes go.
    fn continue_on_new_page(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        next: usize,
    ) -> Under {
        pager.new_page(true);
        let under = Under(rects_len(pager));
        if next >= self.header {
            let rows = 0..self.header;
            // Notes referred to from the header rows belong to their first page.
            let pending = pager.pending.len();
            self.draw_rows(pager, fonts, layout, rows.clone(), pager.y, false, under);
            pager.pending.truncate(pending);
            pager.y += self.rows_height(rows);
        }
        under
    }

    /// Split row `r` across pages, from the current position. Returns
    /// false, drawing nothing, when not even a line of it fits on a page
    /// that already holds rows. Cells merged down from it end with it.
    fn split_row(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        r: usize,
        fresh: bool,
        under: &mut Under,
    ) -> bool {
        let cells = self.cells_in(r..r + 1);
        let min = self.rows.get(r).map_or(0.0, |row| row.height);
        let mut cursors = vec![Cursor::default(); cells.len()];
        let mut first = true;
        loop {
            let (top, limit) = (pager.y, pager.limit());
            if first && !fresh {
                let (need, _) =
                    pager.note_room(self.notes(r..r + 1).into_iter(), pager.notes_fresh());
                let room = cells.iter().all(|g| match g.pieces.first() {
                    Some(piece) => top + g.pad.top + piece.first_line() + need <= limit,
                    None => true,
                });
                if !room {
                    return false;
                }
            }
            let mut used: f32 = 0.0;
            let mut done = true;
            for (g, at) in cells.iter().zip(cursors.iter_mut()) {
                let window = (*at, None, top + g.pad.top, limit - g.pad.bottom, true);
                let (next, height) =
                    draw_flow(pager, fonts, layout, &g.pieces, g.setup, window, true);
                *at = next;
                used = used.max(g.pad.top + height + g.pad.bottom);
                done &= next.piece >= g.pieces.len();
            }
            let height = match (done, first) {
                (true, true) => used.max(min).min(limit - top),
                // Space below a picture in the cell ends at the page's foot.
                (true, false) => used.min(limit - top),
                (false, _) => limit - top,
            };
            draw_boxes(pager, *under, cells.iter().map(|g| (g, top, height)));
            pager.empty = false;
            pager.commit_notes(top + height);
            if done {
                pager.y = top + height;
                return true;
            }
            first = false;
            *under = self.continue_on_new_page(pager, fonts, layout, r);
        }
    }

    /// Draw `rows` whole, the first at `top`.
    #[allow(clippy::too_many_arguments)]
    fn draw_rows(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        rows: Range<usize>,
        top: f32,
        marks: bool,
        under: Under,
    ) {
        // The top of each row in the range, and of the end of the last.
        let mut tops = Vec::with_capacity(rows.len() + 1);
        let mut y = top;
        for row in self.rows.get(rows.clone()).unwrap_or(&[]) {
            tops.push(y);
            y += row.height;
        }
        tops.push(y);
        let placed: Vec<(&GridCell, f32, f32)> = self
            .cells_in(rows.clone())
            .iter()
            .map(|g| {
                let first = g.row - rows.start;
                let last = (first + g.rows).min(tops.len() - 1);
                let y0 = tops.get(first).copied().unwrap_or(top);
                (g, y0, tops.get(last).copied().unwrap_or(y0) - y0)
            })
            .collect();
        draw_boxes(pager, under, placed.iter().copied());
        for (g, y0, height) in placed {
            let slack = (height - g.height).max(0.0);
            let offset = match g.cell.valign {
                VAlign::Top => 0.0,
                VAlign::Center => slack / 2.0,
                VAlign::Bottom => slack,
            };
            // Content past a row of fixed height is cut off, a line at a time.
            let exact = self.rows.get(g.row + g.rows - 1).is_some_and(|r| r.exact);
            let limit = if exact {
                y0 + height - g.pad.bottom
            } else {
                f32::INFINITY
            };
            let window = (
                Cursor::default(),
                None,
                y0 + g.pad.top + offset,
                limit,
                false,
            );
            draw_flow(pager, fonts, layout, &g.pieces, g.setup, window, marks);
        }
    }
}

/// How far back a border drawn twice along a shared edge is looked for:
/// the rects of a row of 16 cells.
const SHARED_EDGE_WINDOW: usize = 64;

fn rects_len(pager: &Pager) -> usize {
    pager.pages.last().map_or(0, |p| p.rects.len())
}

/// Draw cells' fills under what the table drew on the page so far, so that
/// a row's fill never covers the border of the row above, and their
/// borders on top; each cell as `(cell, top, height)`.
fn draw_boxes<'g, 'a: 'g>(
    pager: &mut Pager,
    Under(under): Under,
    cells: impl Iterator<Item = (&'g GridCell<'a>, f32, f32)>,
) {
    let Some(page) = pager.pages.last_mut() else {
        return;
    };
    let mut fills = Vec::new();
    for (g, y, height) in cells {
        if let Some(color) = g.cell.shading {
            push_rect(
                &mut fills,
                Rect {
                    x: g.x,
                    y,
                    width: g.width,
                    height,
                    color,
                },
            );
        }
        let b = g.cell.borders;
        let (x0, x1, y1) = (g.x, g.x + g.width, y + height);
        // Lines centred on the edges; horizontal ones reach over the corners.
        let mut line = |border: Option<Border>, x: f32, y: f32, horizontal: bool| {
            if let Some(Border { width, color }) = border {
                let (w, h) = if horizontal {
                    (g.width + width, width)
                } else {
                    (width, height)
                };
                let rect = Rect {
                    x: x - width / 2.0,
                    y: y - if horizontal { width / 2.0 } else { 0.0 },
                    width: w,
                    height: h,
                    color,
                };
                // Neighbours share an edge: the cell before, or the one above,
                // drew it a few rects back.
                let recent = page.rects.len().saturating_sub(SHARED_EDGE_WINDOW);
                if !page.rects.get(recent..).is_some_and(|r| r.contains(&rect)) {
                    page.rects.push(rect);
                }
            }
        };
        line(b.top, x0, y, true);
        line(b.bottom, x0, y1, true);
        line(b.left, x0, y, false);
        line(b.right, x1, y, false);
    }
    let at = under.min(page.rects.len());
    page.rects.splice(at..at, fills);
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::super::layout;
    use crate::layout::{Fonts, Layout};
    use crate::model::{
        Align, Block, Border, Cell, Document, Inline, ParagraphStyle, Row, RowHeight, RunStyle,
        Sides, Table, VAlign,
    };
    use crate::test_util::{body, document, font, paragraph};

    /// Carlito 11 pt single spacing.
    const LINE: f32 = 13.427_734;
    /// A row of one line between 0.5 pt borders, half of each inside it.
    const ROW: f32 = LINE + 0.5;
    /// The first baseline below the top margin.
    const BASELINE: f32 = 82.473_63;
    const PAD: f32 = 5.4;
    const LOREM: &str = "Typesetting fills each line with as many words as fit, then starts the next line with the word that did not fit. ";

    fn fonts() -> Fonts {
        let mut fonts = Fonts::default();
        let face = body().face;
        fonts.insert(face, font(face, false));
        fonts
    }

    fn cell(text: &str) -> Cell {
        let line = Some(Border {
            width: 0.5,
            color: [0, 0, 0],
        });
        Cell {
            column: 0,
            span: 1,
            rows: 1,
            blocks: vec![Block::Paragraph(paragraph(text, ParagraphStyle::default()))],
            padding: Sides {
                top: 0.0,
                right: PAD,
                bottom: 0.0,
                left: PAD,
            },
            borders: Sides {
                top: line,
                right: line,
                bottom: line,
                left: line,
            },
            shading: None,
            valign: VAlign::Top,
        }
    }

    /// A row of `cells` side by side from the first column.
    fn row(mut cells: Vec<Cell>) -> Row {
        let mut column = 0;
        for cell in &mut cells {
            cell.column = column;
            column += cell.span;
        }
        Row {
            cells,
            height: RowHeight::Auto,
            header: false,
            cant_split: false,
        }
    }

    fn table(columns: &[f32], rows: Vec<Row>) -> Table {
        Table {
            columns: columns.to_vec(),
            indent: 0.0,
            align: Align::Left,
            rows,
        }
    }

    fn doc(blocks: Vec<Block>) -> Document {
        let mut doc = document(Vec::new());
        doc.sections[0].blocks = blocks;
        doc
    }

    fn laid(blocks: Vec<Block>) -> Layout {
        layout(&doc(blocks), &fonts())
    }

    /// Lines of each page: (baseline, x of the first run).
    fn lines(layout: &Layout, page: usize) -> Vec<(f32, f32)> {
        let mut out: Vec<(f32, f32)> = Vec::new();
        for run in &layout.pages[page].runs {
            match out.last_mut() {
                Some(line) if (line.0 - run.y).abs() < 0.01 => line.1 = line.1.min(run.x),
                _ => out.push((run.y, run.x)),
            }
        }
        out
    }

    /// Distinct x positions of a page's runs, rounded to 0.1 pt.
    fn starts(layout: &Layout, page: usize) -> Vec<f32> {
        let mut xs: Vec<f32> = layout.pages[page]
            .runs
            .iter()
            .map(|r| (r.x * 10.0).round() / 10.0)
            .collect();
        xs.sort_by(f32::total_cmp);
        xs.dedup();
        xs
    }

    #[test]
    fn a_table_and_a_rows_end_go_below_a_picture_beside_text() {
        use crate::model::{Offset, WrapSide};
        let tall =
            || super::super::tests::beside(3, Offset::Start, (100.0, 200.0), WrapSide::Wider);
        let t = table(&[468.0], vec![row(vec![cell("Below")])]);
        let out = laid(vec![Block::Paragraph(tall()), Block::Table(t)]);
        let below = lines(&out, 0)[1];
        assert!(below.0 > 72.0 + 200.0 && (below.1 - 72.0 - PAD).abs() < 0.01);
        // In a cell, the row is as tall as the picture.
        let mut first = cell("");
        first.blocks = vec![Block::Paragraph(tall())];
        let t = table(
            &[468.0],
            vec![row(vec![first]), row(vec![cell("Next row")])],
        );
        let out = laid(vec![Block::Table(t)]);
        assert!(lines(&out, 0)[1].0 > 72.0 + 200.0);
    }

    #[test]
    fn a_row_after_a_cell_picture_with_a_page_break_goes_below_it() {
        use crate::model::{Inline, Offset, ParagraphStyle, WrapSide};
        let mut p = super::super::tests::beside(0, Offset::Start, (100.0, 200.0), WrapSide::Wider);
        p.inlines.push(Inline::Text("One".into(), body()));
        p.inlines.push(Inline::PageBreak);
        p.inlines.push(Inline::Text("Two".into(), body()));
        let mut c = cell("");
        c.blocks = vec![Block::Paragraph(p)];
        let out = laid(vec![
            Block::Table(table(&[468.0], vec![row(vec![c]), row(vec![cell("Next")])])),
            Block::Paragraph(paragraph("After", ParagraphStyle::default())),
        ]);
        let image = out.pages[0].images[0];
        // "Two", after the break, isn't drawn over the picture.
        let over = lines(&out, 0)
            .iter()
            .any(|l| l.0 > image.y && l.0 < image.y + 200.0 && l.1 < image.x + 100.0);
        assert!(!over, "{:?}", lines(&out, 0));
        let below: Vec<f32> = lines(&out, 0)
            .iter()
            .map(|l| l.0)
            .filter(|&y| y > image.y + 200.0)
            .collect();
        assert_eq!(below.len(), 2, "{:?}", lines(&out, 0));
    }

    #[test]
    fn a_cell_paragraph_split_from_its_picture_goes_on_at_full_width() {
        use crate::model::{Inline, Offset, ParagraphStyle, WrapSide};
        let mut p =
            super::super::tests::beside(1500, Offset::Start, (100.0, 640.0), WrapSide::Wider);
        if let Some(Inline::Float(_, position, _)) = p.inlines.first_mut() {
            if let Some(wrap) = &mut position.wrap {
                wrap.dist.bottom = 20.0;
            }
        }
        let mut c = cell("");
        c.blocks = vec![Block::Paragraph(p)];
        let mut blocks: Vec<Block> = (0..10)
            .map(|_| Block::Paragraph(paragraph("filler", ParagraphStyle::default())))
            .collect();
        blocks.push(Block::Table(table(&[468.0], vec![row(vec![c])])));
        let out = laid(blocks);
        let page = out
            .pages
            .iter()
            .position(|p| !p.images.is_empty())
            .unwrap_or(0);
        let left = lines(&out, page + 1).first().map(|l| l.1);
        assert!(left.is_some_and(|x| x < 100.0), "{left:?}");
    }

    #[test]
    fn a_cell_paragraph_split_from_its_picture_ends_without_clearing_it() {
        use crate::model::{Inline, Offset, ParagraphStyle, WrapSide};
        // Its lines run past the page, but end above the picture's bottom,
        // 110 pt below it.
        let mut p =
            super::super::tests::beside(680, Offset::Start, (100.0, 640.0), WrapSide::Wider);
        if let Some(Inline::Float(_, position, _)) = p.inlines.first_mut() {
            if let Some(wrap) = &mut position.wrap {
                wrap.dist.bottom = 110.0;
            }
        }
        let mut c = cell("");
        c.blocks = vec![
            Block::Paragraph(p),
            Block::Paragraph(paragraph("Next", ParagraphStyle::default())),
        ];
        let out = laid(vec![Block::Table(table(&[468.0], vec![row(vec![c])]))]);
        // "Next" follows the paragraph's last lines on the next page.
        let lines = lines(&out, 1);
        let gap = lines.windows(2).last().map(|w| w[1].0 - w[0].0);
        assert!(gap.is_some_and(|g| g < 20.0), "{gap:?} {lines:?}");
    }

    #[test]
    fn a_row_of_fixed_height_cuts_a_paragraph_with_a_picture_a_line_at_a_time() {
        use crate::model::{Offset, ParagraphStyle, WrapSide};
        let mut c = cell("Intro");
        c.blocks.push(Block::Paragraph(super::super::tests::beside(
            3,
            Offset::Start,
            (100.0, 100.0),
            WrapSide::Wider,
        )));
        let mut r = row(vec![c]);
        r.height = RowHeight::Exact(60.0);
        let out = laid(vec![
            Block::Table(table(&[468.0], vec![r])),
            Block::Paragraph(paragraph("After", ParagraphStyle::default())),
        ]);
        // Its first line still shows.
        assert!(lines(&out, 0).len() >= 3, "{:?}", lines(&out, 0));
    }

    #[test]
    fn a_cell_paragraph_whose_picture_doesnt_fit_continues_on_the_next_page() {
        use crate::model::{Offset, ParagraphStyle, WrapSide};
        let mut c = cell("");
        c.blocks = vec![
            Block::Paragraph(paragraph(&"word ".repeat(500), ParagraphStyle::default())),
            Block::Paragraph(super::super::tests::beside(
                3,
                Offset::Start,
                (100.0, 300.0),
                WrapSide::Wider,
            )),
        ];
        let out = laid(vec![Block::Table(table(&[468.0], vec![row(vec![c])]))]);
        assert!(out.pages.len() > 1);
        let pages: Vec<usize> = out.pages.iter().map(|p| p.images.len()).collect();
        // On the page where it starts, with room for all of it.
        let page = pages.iter().position(|&n| n == 1).unwrap_or(0);
        let image = out.pages[page].images[0];
        assert!(image.y + 300.0 <= 720.0 + 0.01, "{pages:?} {}", image.y);
    }
    #[test]
    fn a_row_whose_picture_doesnt_fit_starts_on_the_next_page() {
        use crate::model::{Offset, ParagraphStyle, WrapSide};
        let mut c = cell("");
        c.blocks = vec![Block::Paragraph(super::super::tests::beside(
            200,
            Offset::Start,
            (100.0, 400.0),
            WrapSide::Wider,
        ))];
        let mut blocks: Vec<Block> = (0..30)
            .map(|_| Block::Paragraph(paragraph("x", ParagraphStyle::default())))
            .collect();
        blocks.push(Block::Table(table(&[468.0], vec![row(vec![c])])));
        let out = laid(blocks);
        assert!(out.pages[0].images.is_empty());
        assert_eq!(out.pages[1].images.len(), 1);
    }

    #[test]
    fn places_cells_on_the_grid_columns() {
        let t = table(&[100.0, 200.0], vec![row(vec![cell("A"), cell("B")])]);
        let laid = laid(vec![Block::Table(t)]);
        assert_eq!(starts(&laid, 0), vec![72.0 + PAD, 172.0 + PAD]);
        // Four borders a cell, the top and bottom across the corners; the
        // edge the cells share is drawn once.
        let rects = &laid.pages[0].rects;
        assert_eq!(rects.len(), 7);
        let top = rects[0];
        assert_eq!(
            (top.x, top.y, top.width, top.height),
            (71.75, 71.75, 100.5, 0.5)
        );
        let right = rects[3];
        assert_eq!((right.x, right.height), (171.75, ROW));
    }

    #[test]
    fn wraps_text_within_a_cell() {
        let t = table(&[100.0, 200.0], vec![row(vec![cell(LOREM), cell("B")])]);
        let laid = laid(vec![
            Block::Table(t),
            Block::Paragraph(paragraph("After", ParagraphStyle::default())),
        ]);
        let lines = lines(&laid, 0);
        // Every line of the first cell starts at its padding; the paragraph
        // after the table starts below the row.
        let after = lines.last().unwrap();
        let first: Vec<f32> = lines
            .iter()
            .filter(|l| l.1 < 172.0 && l.1 > 72.0)
            .map(|l| l.0)
            .collect();
        assert!(first.len() >= 4, "{lines:?}");
        let last = first.iter().copied().fold(0.0, f32::max);
        assert!((after.0 - last - LINE - 0.25).abs() < 0.01, "{lines:?}");
        for run in &laid.pages[0].runs[..laid.pages[0].runs.len() - 1] {
            assert!(run.x < 172.0 || (run.x - 177.4).abs() < 0.01);
        }
    }

    #[test]
    fn aligns_the_table_in_the_text_area() {
        let mut t = table(&[100.0], vec![row(vec![cell("A")])]);
        t.align = Align::Center;
        assert_eq!(
            starts(&laid(vec![Block::Table(t.clone())]), 0),
            vec![256.0 + PAD]
        );
        t.align = Align::Right;
        assert_eq!(
            starts(&laid(vec![Block::Table(t.clone())]), 0),
            vec![440.0 + PAD]
        );
        t.align = Align::Left;
        t.indent = 20.0;
        assert_eq!(starts(&laid(vec![Block::Table(t)]), 0), vec![92.0 + PAD]);
    }

    #[test]
    fn spans_columns_and_skips_grid_before() {
        let mut wide = cell(&"word ".repeat(20));
        wide.span = 2;
        let mut skipped = row(vec![cell("C")]);
        skipped.cells[0].column = 1;
        let t = table(&[100.0, 200.0], vec![row(vec![wide]), skipped]);
        let laid = laid(vec![Block::Table(t)]);
        let lines = lines(&laid, 0);
        // 20 words fit on fewer lines across both columns than in one.
        assert!(lines.len() <= 3, "{lines:?}");
        assert_eq!(lines.last().unwrap().1, 172.0 + PAD);
    }

    #[test]
    fn merges_cells_down_rows() {
        let mut merged = cell(&LOREM.repeat(2));
        merged.rows = 2;
        let mut two = row(vec![cell("2")]);
        two.cells[0].column = 1;
        let t = table(
            &[100.0, 200.0],
            vec![
                row(vec![merged, cell("1")]),
                two,
                row(vec![cell("x"), cell("3")]),
            ],
        );
        let laid = laid(vec![Block::Table(t)]);
        let page = &laid.pages[0];
        let merged_lines = page
            .runs
            .iter()
            .filter(|r| r.x < 172.0 && r.y < 160.0)
            .count();
        let right: Vec<f32> = page
            .runs
            .iter()
            .filter(|r| r.x > 172.0)
            .map(|r| r.y)
            .collect();
        assert!(merged_lines > 4);
        // The first row stays one line tall; the last merged row grows to
        // fit the merged text, and the third row starts below it.
        assert!((right[1] - right[0] - ROW).abs() < 0.01, "{right:?}");
        assert!(
            right[2] > BASELINE + (merged_lines - 1) as f32 * LINE,
            "{right:?}"
        );
        // No border between the merged rows: the first column has a top
        // line, one under the merged rows (shared with row 3) and a bottom.
        let lines = page
            .rects
            .iter()
            .filter(|r| r.x < 100.0 && r.height < 1.0)
            .count();
        assert_eq!(lines, 3);
    }

    #[test]
    fn cuts_off_content_past_an_exact_height() {
        let mut fixed = row(vec![cell(&LOREM.repeat(3))]);
        fixed.height = RowHeight::Exact(30.0);
        let laid = laid(vec![Block::Table(table(
            &[100.0],
            vec![fixed, row(vec![cell("next")])],
        ))]);
        let page = &laid.pages[0];
        // Two lines fit in 30 pt; the next row's text follows the row.
        assert_eq!(page.runs.iter().filter(|r| r.y < 102.0).count(), 2);
        assert!(page.runs.last().unwrap().y > 102.0);
    }

    #[test]
    fn splits_what_no_page_holds_whole() {
        let mut whole = row(vec![cell(&LOREM.repeat(90))]);
        whole.cant_split = true;
        let mut merged = cell(&LOREM.repeat(90));
        merged.rows = 2;
        let mut second = row(vec![cell("b")]);
        second.cells[0].column = 1;
        for rows in [vec![whole], vec![row(vec![merged, cell("a")]), second]] {
            let laid = laid(vec![Block::Table(table(&[150.0, 150.0], rows))]);
            assert!(laid.pages.len() >= 2);
            for page in &laid.pages {
                assert!(page.runs.iter().all(|r| r.y <= 720.0));
            }
        }
    }

    #[test]
    fn keeps_header_rows_with_the_first_row() {
        let filler = paragraph(&LOREM.repeat(44), ParagraphStyle::default());
        let mut head = row(vec![cell("Head")]);
        head.header = true;
        let t = table(
            &[200.0],
            vec![
                head,
                row(vec![cell(&LOREM.repeat(4))]),
                row(vec![cell("c")]),
            ],
        );
        let laid = laid(vec![Block::Paragraph(filler), Block::Table(t)]);
        // The header doesn't stay behind alone: page 1 holds no table.
        assert!(laid.pages[0].rects.is_empty());
        assert_eq!(laid.pages.len(), 2);
    }

    #[test]
    fn paints_fills_under_the_borders_above() {
        let mut lower = cell("B");
        lower.shading = Some([0, 0, 255]);
        lower.borders.top = None;
        let laid = laid(vec![Block::Table(table(
            &[100.0],
            vec![row(vec![cell("A")]), row(vec![lower])],
        ))]);
        let rects = &laid.pages[0].rects;
        let fill = rects.iter().position(|r| r.color == [0, 0, 255]).unwrap();
        // The first row's bottom border reaches into the second row and is
        // painted after its fill.
        let border = rects
            .iter()
            .rposition(|r| r.color == [0, 0, 0] && (r.y - (71.75 + ROW)).abs() < 0.01);
        assert!(border.is_some_and(|b| b > fill), "{rects:?}");
    }

    #[test]
    fn honours_row_height_rules() {
        let mut tall = row(vec![cell("A")]);
        tall.height = RowHeight::AtLeast(50.0);
        let mut exact = row(vec![cell(&LOREM.repeat(3))]);
        exact.height = RowHeight::Exact(20.0);
        let t = table(&[100.0], vec![tall, exact, row(vec![cell("B")])]);
        let laid = laid(vec![Block::Table(t)]);
        let left = laid.pages[0]
            .rects
            .iter()
            .filter(|r| r.x < 72.0 && r.height > 1.0);
        let heights: Vec<f32> = left.map(|r| r.height).collect();
        assert_eq!(heights, vec![50.0, 20.0, ROW]);
    }

    #[test]
    fn centres_content_vertically() {
        let mut middle = cell("M");
        middle.valign = VAlign::Center;
        let mut low = cell("L");
        low.valign = VAlign::Bottom;
        let mut r = row(vec![middle, low, cell("T")]);
        r.height = RowHeight::Exact(100.0);
        let laid = laid(vec![Block::Table(table(&[100.0, 100.0, 100.0], vec![r]))]);
        let y = |x: f32| {
            laid.pages[0]
                .runs
                .iter()
                .find(|r| r.x > x && r.x < x + 100.0)
                .unwrap()
                .y
        };
        let top = y(272.0);
        assert!((y(72.0) - (top + (100.0 - ROW) / 2.0)).abs() < 0.01);
        assert!((y(172.0) - (top + 100.0 - ROW)).abs() < 0.01);
    }

    #[test]
    fn repeats_header_rows_on_each_page() {
        let mut head = row(vec![cell("Head")]);
        head.header = true;
        let mut rows = vec![head];
        rows.extend((0..100).map(|_| row(vec![cell("row")])));
        let laid = laid(vec![Block::Table(table(&[100.0], rows))]);
        assert!(laid.pages.len() >= 3);
        let first = laid.pages[0].runs[0].glyphs.clone();
        for page in &laid.pages {
            assert_eq!(page.runs[0].glyphs, first);
            assert!(page.runs[1].glyphs != first);
            assert!(page.runs.last().unwrap().y <= 720.0);
        }
    }

    /// A cell referring to footnote `n`, whose text is set at 9 pt.
    fn with_note(mut c: Cell, n: usize) -> Cell {
        if let Some(Block::Paragraph(p)) = c.blocks.first_mut() {
            p.inlines.push(Inline::Note(n, "1".into(), body()));
        }
        c
    }

    fn note() -> Vec<Block> {
        let mut style = body();
        style.size = 9.0;
        let mut p = paragraph("Note", ParagraphStyle::default());
        p.inlines = vec![Inline::Text("Note".into(), style)];
        vec![Block::Paragraph(p)]
    }

    /// Pages holding text at 9 pt: footnotes.
    fn note_pages(laid: &Layout) -> Vec<usize> {
        (0..laid.pages.len())
            .filter(|&i| laid.pages[i].runs.iter().any(|r| r.size == 9.0))
            .collect()
    }

    #[test]
    fn a_note_in_a_header_row_is_placed_once() {
        let mut head = row(vec![with_note(cell("Head"), 0)]);
        head.header = true;
        let mut rows = vec![head];
        rows.extend((0..100).map(|_| row(vec![cell("row")])));
        let mut d = doc(vec![Block::Table(table(&[200.0], rows))]);
        d.footnotes = vec![note()];
        let laid = layout(&d, &fonts());
        assert!(laid.pages.len() >= 3);
        assert_eq!(note_pages(&laid), [0]);
    }

    #[test]
    fn a_row_moves_with_its_note() {
        // Wherever the row falls, its note starts on the same page.
        for before in 40..56 {
            let mut rows: Vec<Row> = (0..before).map(|_| row(vec![cell("row")])).collect();
            let mut big = cell("Ref");
            if let Some(Block::Paragraph(p)) = big.blocks.first_mut() {
                p.inlines = vec![Inline::Text(
                    "Ref".into(),
                    RunStyle {
                        size: 14.0,
                        ..body()
                    },
                )];
            }
            rows.push(row(vec![with_note(big, 0)]));
            let mut d = doc(vec![Block::Table(table(&[200.0], rows))]);
            d.footnotes = vec![note()];
            let laid = layout(&d, &fonts());
            let reference = (0..laid.pages.len())
                .find(|&i| laid.pages[i].runs.iter().any(|r| r.size == 14.0))
                .unwrap();
            assert_eq!(note_pages(&laid), [reference], "after {before} rows");
        }
    }

    #[test]
    fn splits_a_tall_row_across_pages() {
        let t = table(
            &[200.0],
            vec![row(vec![cell(&LOREM.repeat(80)), cell("B")])],
        );
        let laid = laid(vec![Block::Table(t)]);
        assert!(laid.pages.len() >= 2);
        for page in &laid.pages {
            // Each part is boxed, and stays above the bottom margin.
            assert!(page.rects.iter().any(|r| r.height > 100.0));
            assert!(page.runs.iter().all(|r| r.y <= 720.0));
        }
    }

    #[test]
    fn moves_a_row_that_cant_split() {
        let filler = paragraph(&LOREM.repeat(40), ParagraphStyle::default());
        let mut whole = row(vec![cell(&LOREM.repeat(4))]);
        whole.cant_split = true;
        let blocks = |r: Row| {
            vec![
                Block::Paragraph(filler.clone()),
                Block::Table(table(&[200.0], vec![r])),
            ]
        };
        let split = laid(blocks(row(vec![cell(&LOREM.repeat(4))])));
        let moved = laid(blocks(whole));
        assert_eq!(split.pages.len(), 2);
        assert!(!split.pages[0].rects.is_empty());
        assert!(moved.pages[0].rects.is_empty());
        assert_eq!(moved.pages[1].runs[0].y, BASELINE + 0.25);
    }

    #[test]
    fn keeps_a_heading_with_the_table() {
        let filler = paragraph(&LOREM.repeat(43), ParagraphStyle::default());
        let mut heading = paragraph("Heading", ParagraphStyle::default());
        heading.style.keep_next = true;
        let t = table(&[200.0], vec![row(vec![cell(&LOREM.repeat(3))])]);
        let laid = laid(vec![
            Block::Paragraph(filler),
            Block::Paragraph(heading),
            Block::Table(t),
        ]);
        assert_eq!(laid.pages.len(), 2);
        assert_eq!(laid.pages[1].runs[0].x, 72.0);
        assert!(laid.pages[1].runs[0].glyphs.len() == 7);
    }

    #[test]
    fn nests_tables_in_cells() {
        let inner = table(&[80.0], vec![row(vec![cell("inner")])]);
        let mut outer = cell("outer");
        outer.blocks.push(Block::Table(inner));
        outer.blocks.push(Block::Paragraph(paragraph(
            "after",
            ParagraphStyle::default(),
        )));
        let laid = laid(vec![Block::Table(table(&[200.0], vec![row(vec![outer])]))]);
        let lines = lines(&laid, 0);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].1, 72.0 + PAD + PAD);
        assert_eq!(lines[2].1, 72.0 + PAD);
        // The paragraph after the nested table sits below it.
        assert!((lines[2].0 - lines[1].0 - LINE - 0.25).abs() < 0.01);
    }

    #[test]
    fn shades_cells_under_their_borders() {
        let mut shaded = cell("S");
        shaded.shading = Some([200, 220, 240]);
        let laid = laid(vec![Block::Table(table(
            &[100.0, 100.0],
            vec![row(vec![shaded, cell("B")])],
        ))]);
        let rects = &laid.pages[0].rects;
        assert_eq!(rects[0].color, [200, 220, 240]);
        assert_eq!(
            (rects[0].x, rects[0].width, rects[0].height),
            (72.0, 100.0, ROW)
        );
        assert!(rects[1..].iter().all(|r| r.color == [0, 0, 0]));
    }
}
