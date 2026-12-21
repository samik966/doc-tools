//! Tables: columns from the grid, rows as tall as their tallest cell,
//! rows split across pages and header rows repeated, as Word does.

use super::{
    draw_flow, measure_blocks, push_rect, Cursor, FieldValues, Fonts, Layout, Pager, Piece,
};
use crate::layout::Rect;
use crate::model::{Align, Border, Cell, Merge, PageSetup, RowHeight, Sides, Table, VAlign};
use std::ops::Range;

/// A table measured for the width it is laid out in.
pub(super) struct Grid<'a> {
    pub(super) rows: Vec<GridRow>,
    cells: Vec<GridCell<'a>>,
    /// Leading rows repeated at the top of each page the table continues on.
    header: usize,
}

pub(super) struct GridRow {
    height: f32,
    /// Neither split across pages nor stretched.
    whole: bool,
}

/// A cell with its place in the grid and its measured content.
struct GridCell<'a> {
    cell: &'a Cell,
    /// First grid column and row, and rows covered (more than one in a
    /// vertical merge).
    column: usize,
    row: usize,
    rows: usize,
    /// The bottom border of the last cell of a vertical merge.
    bottom: Option<Border>,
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

        let mut rows = Vec::with_capacity(table.rows.len());
        let mut cells: Vec<GridCell> = Vec::new();
        for (r, row) in table.rows.iter().enumerate() {
            let mut column = row.skip;
            for cell in &row.cells {
                let span = cell.span.max(1);
                let (x0, x1) = (edge(column), edge(column + span));
                if cell.merge == Merge::Continue {
                    let above = cells
                        .iter_mut()
                        .rev()
                        .find(|g| g.column == column && g.row + g.rows == r);
                    if let Some(above) = above {
                        above.rows += 1;
                        above.bottom = cell.borders.bottom;
                        column += span;
                        continue;
                    }
                }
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
                    column,
                    row: r,
                    rows: 1,
                    bottom: cell.borders.bottom,
                    x: x0,
                    width: x1 - x0,
                    pad,
                    setup: cell_setup,
                    pieces,
                    height,
                });
                column += span;
            }
            let tallest = cells
                .iter()
                .filter(|g| g.row == r && g.rows == 1)
                .map(|g| g.height)
                .fold(0.0, f32::max);
            let (height, whole) = match row.height {
                RowHeight::Auto => (tallest, row.cant_split),
                RowHeight::AtLeast(h) => (tallest.max(h), row.cant_split),
                RowHeight::Exact(h) => (h, true),
            };
            rows.push(GridRow { height, whole });
        }
        // A merged cell taller than its rows stretches the last of them.
        for g in cells.iter().filter(|g| g.rows > 1) {
            let span = g.row..g.row + g.rows;
            let have: f32 = rows
                .get(span.clone())
                .unwrap_or(&[])
                .iter()
                .map(|r| r.height)
                .sum();
            let exact = table
                .rows
                .get(span.end - 1)
                .is_some_and(|r| matches!(r.height, RowHeight::Exact(_)));
            if let Some(last) = rows.get_mut(span.end - 1).filter(|_| !exact) {
                last.height += (g.height - have).max(0.0);
            }
        }
        let header = table.rows.iter().take_while(|r| r.header).count();
        Grid {
            header: if header < rows.len() { header } else { 0 },
            rows,
            cells,
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.rows.iter().map(|r| r.height).sum()
    }

    /// Height of the rows that must start on the same page as the first:
    /// the first row, or the rows a vertical merge in it spans.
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

    /// The end of the rows kept together with row `start`: vertical merges
    /// that begin in them.
    fn group_end(&self, start: usize) -> usize {
        let mut end = start + 1;
        let mut row = start;
        while row < end {
            for g in self.cells.iter().filter(|g| g.row == row) {
                end = end.max(g.row + g.rows);
            }
            row += 1;
        }
        end.min(self.rows.len())
    }

    /// Place the table in the body from the pager's position: rows that
    /// don't fit split across pages or move to the next, below the header
    /// rows repeated there.
    pub(super) fn place(&self, pager: &mut Pager, fonts: &Fonts, layout: &mut Layout) {
        // Nothing but repeated header rows on the page yet.
        let mut fresh = pager.empty;
        let mut start = 0;
        while start < self.rows.len() {
            let end = self.group_end(start);
            let height = self.rows_height(start..end);
            if pager.y + height > pager.limit() + 0.01 {
                let row = self.rows.get(start).filter(|_| end == start + 1);
                if let Some(row) = row.filter(|r| !r.whole) {
                    if self.split_row(pager, fonts, layout, start, row, fresh) {
                        start = end;
                        fresh = false;
                        continue;
                    }
                }
                if !fresh {
                    self.continue_on_new_page(pager, fonts, layout, start);
                    fresh = true;
                    continue;
                }
            }
            self.draw_rows(pager, fonts, layout, start..end, pager.y, true);
            pager.y += height;
            pager.empty = false;
            fresh = false;
            start = end;
        }
    }

    /// Start a new page and draw the header rows on it, unless the table
    /// is still in them.
    fn continue_on_new_page(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        next: usize,
    ) {
        pager.new_page(true);
        if next >= self.header {
            let rows = 0..self.header;
            self.draw_rows(pager, fonts, layout, rows.clone(), pager.y, false);
            pager.y += self.rows_height(rows);
        }
    }

    /// Split row `r` across pages, from the current position. Returns
    /// false, drawing nothing, when not even a line of it fits on a page
    /// that already holds rows.
    fn split_row(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        r: usize,
        row: &GridRow,
        fresh: bool,
    ) -> bool {
        let cells: Vec<&GridCell> = self.cells.iter().filter(|g| g.row == r).collect();
        let mut cursors = vec![Cursor::default(); cells.len()];
        let mut first = true;
        loop {
            let (top, limit) = (pager.y, pager.limit());
            if first && !fresh {
                let room = cells.iter().all(|g| {
                    let fits = first_line(g).is_some_and(|h| top + g.pad.top + h <= limit);
                    fits || g.pieces.is_empty()
                });
                if !room {
                    return false;
                }
            }
            // Boxes go under the content drawn next: highlights in cells.
            let page = pager.pages.len().saturating_sub(1);
            let under = pager.pages.get(page).map_or(0, |p| p.rects.len());
            let mut used: f32 = 0.0;
            let mut done = true;
            for (g, at) in cells.iter().zip(cursors.iter_mut()) {
                let pad = g.pad;
                let window = (*at, top + pad.top, limit - pad.bottom);
                let (next, height) =
                    draw_flow(pager, fonts, layout, &g.pieces, g.setup, window, true);
                *at = next;
                used = used.max(pad.top + height + pad.bottom);
                done &= next.piece >= g.pieces.len();
            }
            let height = if done {
                if first {
                    used.max(row.height)
                } else {
                    used
                }
            } else {
                limit - top
            };
            if let Some(page) = pager.pages.get_mut(page) {
                let mut boxes = Vec::new();
                draw_boxes(&mut boxes, cells.iter().map(|g| (*g, top, height)));
                let at = under.min(page.rects.len());
                page.rects.splice(at..at, boxes);
            }
            pager.empty = false;
            if done {
                pager.y = top + height;
                return true;
            }
            first = false;
            self.continue_on_new_page(pager, fonts, layout, r);
        }
    }

    /// Draw `rows` whole, the first at `top`.
    pub(super) fn draw_rows(
        &self,
        pager: &mut Pager,
        fonts: &Fonts,
        layout: &mut Layout,
        rows: Range<usize>,
        top: f32,
        marks: bool,
    ) {
        // The top of each row in the range.
        let mut tops = Vec::with_capacity(rows.len() + 1);
        let mut y = top;
        for row in self.rows.get(rows.clone()).unwrap_or(&[]) {
            tops.push(y);
            y += row.height;
        }
        tops.push(y);
        let placed: Vec<(&GridCell, f32, f32)> = self
            .cells
            .iter()
            .filter(|g| rows.contains(&g.row))
            .map(|g| {
                let first = g.row - rows.start;
                let last = (first + g.rows).min(tops.len() - 1);
                let y0 = tops.get(first).copied().unwrap_or(top);
                (g, y0, tops.get(last).copied().unwrap_or(y0) - y0)
            })
            .collect();
        let page = pager.pages.len().saturating_sub(1);
        if let Some(page) = pager.pages.get_mut(page) {
            draw_boxes(&mut page.rects, placed.iter().copied());
        }
        for (g, y0, height) in placed {
            let pad = g.pad;
            let slack = (height - g.height).max(0.0);
            let offset = match g.cell.valign {
                VAlign::Top => 0.0,
                VAlign::Center => slack / 2.0,
                VAlign::Bottom => slack,
            };
            let window = (Cursor::default(), y0 + pad.top + offset, f32::INFINITY);
            draw_flow(pager, fonts, layout, &g.pieces, g.setup, window, marks);
        }
    }
}

/// Height of a cell's first line, space before included.
fn first_line(g: &GridCell) -> Option<f32> {
    match g.pieces.first()? {
        Piece::Paragraph(m) => Some(m.before + m.heights.first().map_or(0.0, |&(h, _)| h)),
        Piece::Table(grid) => Some(grid.first_rows()),
    }
}

/// Draw cells' shading, then their borders, each as `(cell, top, height)`.
fn draw_boxes<'g, 'a: 'g>(
    rects: &mut Vec<Rect>,
    cells: impl Iterator<Item = (&'g GridCell<'a>, f32, f32)> + Clone,
) {
    for (g, y, height) in cells.clone() {
        if let Some(color) = g.cell.shading {
            push_rect(
                rects,
                Rect {
                    x: g.x,
                    y,
                    width: g.width,
                    height,
                    color,
                },
            );
        }
    }
    for (g, y, height) in cells {
        let b = g.cell.borders;
        let (x0, x1, y1) = (g.x, g.x + g.width, y + height);
        // Lines centred on the edges; horizontal ones reach over the corners.
        if let Some(t) = b.top {
            line(
                rects,
                t,
                x0 - t.width / 2.0,
                y - t.width / 2.0,
                g.width + t.width,
                t.width,
            );
        }
        if let Some(t) = g.bottom {
            line(
                rects,
                t,
                x0 - t.width / 2.0,
                y1 - t.width / 2.0,
                g.width + t.width,
                t.width,
            );
        }
        if let Some(t) = b.left {
            line(rects, t, x0 - t.width / 2.0, y, t.width, height);
        }
        if let Some(t) = b.right {
            line(rects, t, x1 - t.width / 2.0, y, t.width, height);
        }
    }
}

fn line(rects: &mut Vec<Rect>, border: Border, x: f32, y: f32, width: f32, height: f32) {
    rects.push(Rect {
        x,
        y,
        width,
        height,
        color: border.color,
    });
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
        Align, Block, Border, Cell, Document, Merge, ParagraphStyle, Row, RowHeight, Sides, Table,
        VAlign,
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
            span: 1,
            merge: Merge::None,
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

    fn row(cells: Vec<Cell>) -> Row {
        Row {
            cells,
            skip: 0,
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
    fn places_cells_on_the_grid_columns() {
        let t = table(&[100.0, 200.0], vec![row(vec![cell("A"), cell("B")])]);
        let laid = laid(vec![Block::Table(t)]);
        assert_eq!(starts(&laid, 0), vec![72.0 + PAD, 172.0 + PAD]);
        // Four borders a cell, the top and bottom across the corners.
        let rects = &laid.pages[0].rects;
        assert_eq!(rects.len(), 8);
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
        skipped.skip = 1;
        let t = table(&[100.0, 200.0], vec![row(vec![wide]), skipped]);
        let laid = laid(vec![Block::Table(t)]);
        let lines = lines(&laid, 0);
        // 20 words fit on fewer lines across both columns than in one.
        assert!(lines.len() <= 3, "{lines:?}");
        assert_eq!(lines.last().unwrap().1, 172.0 + PAD);
    }

    #[test]
    fn merges_cells_down_rows() {
        let mut start = cell(&LOREM.repeat(2));
        start.merge = Merge::Start;
        let mut cont = cell("ignored");
        cont.merge = Merge::Continue;
        let t = table(
            &[100.0, 200.0],
            vec![
                row(vec![start, cell("1")]),
                row(vec![cont, cell("2")]),
                row(vec![cell("x"), cell("3")]),
            ],
        );
        let laid = laid(vec![Block::Table(t)]);
        let page = &laid.pages[0];
        let merged_lines = page.runs.iter().filter(|r| r.x < 172.0).count();
        // The merged cell's text pushes the second row down to fit it; the
        // third row starts below it.
        let x = page
            .runs
            .iter()
            .find(|r| (r.x - 77.4).abs() < 0.01 && r.y > 72.0 + merged_lines as f32 * LINE - 1.0);
        let three = page
            .runs
            .iter()
            .find(|r| r.x > 172.0 && r.y > 72.0 + 2.0 * LINE)
            .unwrap();
        assert!(merged_lines > 4);
        assert!(x.is_some());
        assert!(
            three.y > 72.0 + (merged_lines - 1) as f32 * LINE,
            "{three:?}"
        );
        // No borders between the merged rows: the first column has one
        // top and one bottom line for rows 1 and 2.
        let tops = page
            .rects
            .iter()
            .filter(|r| r.x < 100.0 && r.height < 1.0)
            .count();
        assert_eq!(tops, 4);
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
