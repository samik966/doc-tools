//! Tables (§17.4): table, row and cell properties, table styles with
//! their conditional formatting (§17.7.6), and their resolution into the
//! typeset model: merges, each cell's borders, fill and margins.

use crate::styles::{hex_color, number, on_off, twips, ParaProps, RunProps, Styles};
use crate::xml::{Element, Ns};
use typeset::model::{Align, Block, Border, Cell, Row, RowHeight, Sides, Table, VAlign};

/// Word's default cell margins: 0.075 inch left and right.
const CELL_MARGIN: f32 = 5.4;

/// A border as written: `Some(None)` turns an inherited one off.
type Edge = Option<Option<Border>>;

/// Sides by index, as Word names them in borders and margins; tables and
/// table style parts add the borders between rows and between columns.
const TOP: usize = 0;
const LEFT: usize = 1;
const BOTTOM: usize = 2;
const RIGHT: usize = 3;
const INSIDE_H: usize = 4;
const INSIDE_V: usize = 5;
const SIDES: [&[&str]; 6] = [
    &["top"],
    &["left", "start"],
    &["bottom"],
    &["right", "end"],
    &["insideH"],
    &["insideV"],
];

/// The first `N` sides of `e`, each read with `read`.
fn sides<T, const N: usize>(e: &Element, read: impl Fn(&Element) -> T) -> [Option<T>; N] {
    std::array::from_fn(|i| {
        let names = SIDES.get(i).copied().unwrap_or(&[]);
        names.iter().find_map(|n| e.child(Ns::W, n)).map(&read)
    })
}

/// `over`'s values where set, else `base`'s.
fn layered<T: Copy, const N: usize>(base: [Option<T>; N], over: [Option<T>; N]) -> [Option<T>; N] {
    std::array::from_fn(|i| {
        over.get(i)
            .copied()
            .flatten()
            .or(base.get(i).copied().flatten())
    })
}

/// Cell margins (`w:tblCellMar`, `w:tcMar`).
fn margins(e: &Element) -> [Option<f32>; 4] {
    sides(e, measure).map(Option::flatten)
}

/// What a table style gives a cell's content: paragraph and run
/// properties, and the fill behind it (for automatic text colour).
#[derive(Debug, Clone, Default)]
pub struct CellStyle {
    pub para: ParaProps,
    pub run: RunProps,
    pub fill: Option<[u8; 3]>,
}

/// Table-level properties as written (`w:tblPr`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableProps {
    pub style: Option<String>,
    pub indent: Option<f32>,
    pub align: Option<Align>,
    /// Top, left, bottom, right, between rows, between columns.
    pub borders: [Edge; 6],
    pub margins: [Option<f32>; 4],
    pub shading: Option<Option<[u8; 3]>>,
    pub look: Option<u16>,
    pub row_band: Option<usize>,
    pub column_band: Option<usize>,
}

/// Cell properties as written (`w:tcPr`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellProps {
    pub span: usize,
    /// `w:vMerge`: `Some(true)` starts a vertical merge, `Some(false)`
    /// continues the one above.
    pub merge: Option<bool>,
    /// A legacy horizontal merge continued from the cell before.
    pub merged_left: bool,
    /// As in `TableProps`: a table style part's borders between its cells
    /// come last.
    pub borders: [Edge; 6],
    pub shading: Option<Option<[u8; 3]>>,
    pub margins: [Option<f32>; 4],
    pub valign: Option<VAlign>,
    /// Preferred width, for columns the grid lacks.
    pub width: Option<f32>,
}

/// Row properties (`w:trPr`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowProps {
    pub skip: usize,
    pub height: RowHeight,
    pub header: bool,
    pub cant_split: bool,
}

/// Formatting a table style gives the whole table or one of its parts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Format {
    pub para: ParaProps,
    pub run: RunProps,
    pub table: TableProps,
    pub cell: CellProps,
}

impl Format {
    fn parse(e: &Element) -> Format {
        Format {
            para: e
                .child(Ns::W, "pPr")
                .map(ParaProps::parse)
                .unwrap_or_default(),
            run: e
                .child(Ns::W, "rPr")
                .map(RunProps::parse)
                .unwrap_or_default(),
            table: e
                .child(Ns::W, "tblPr")
                .map(TableProps::parse)
                .unwrap_or_default(),
            cell: e
                .child(Ns::W, "tcPr")
                .map(CellProps::parse)
                .unwrap_or_default(),
        }
    }

    fn overlay(&self, over: &Format) -> Format {
        Format {
            para: self.para.overlay(&over.para),
            run: self.run.overlay(&over.run),
            table: self.table.overlay(&over.table),
            cell: self.cell.overlay(&over.cell),
        }
    }
}

/// Parts of a table a style formats on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Band1Vert,
    Band2Vert,
    Band1Horz,
    Band2Horz,
    FirstCol,
    LastCol,
    FirstRow,
    LastRow,
    NeCell,
    NwCell,
    SeCell,
    SwCell,
}

/// The parts by name, in the order they apply (§17.7.6).
const PARTS: [(&str, Part); 12] = [
    ("band1Vert", Part::Band1Vert),
    ("band2Vert", Part::Band2Vert),
    ("band1Horz", Part::Band1Horz),
    ("band2Horz", Part::Band2Horz),
    ("firstCol", Part::FirstCol),
    ("lastCol", Part::LastCol),
    ("firstRow", Part::FirstRow),
    ("lastRow", Part::LastRow),
    ("neCell", Part::NeCell),
    ("nwCell", Part::NwCell),
    ("seCell", Part::SeCell),
    ("swCell", Part::SwCell),
];

/// Where a cell sits: its row of `rows`, its first grid column, and
/// whether it is the first or last cell of its row.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub row: usize,
    pub rows: usize,
    pub column: usize,
    pub first: bool,
    pub last: bool,
}

impl Place {
    /// Which of the cell's edges (top, left, bottom, right) are outer
    /// edges of the table.
    fn outer(self) -> [bool; 4] {
        [
            self.row == 0,
            self.first,
            self.row + 1 == self.rows,
            self.last,
        ]
    }
}

/// The four edges of a cell from six borders: an edge on the outside of
/// the formatted region takes that side, one inside it the border between
/// rows or columns.
fn edges(borders: &[Edge; 6], outer: [bool; 4]) -> [Edge; 6] {
    std::array::from_fn(|i| {
        let inside = if i % 2 == 0 { INSIDE_H } else { INSIDE_V };
        let at = if outer.get(i).copied().unwrap_or(true) {
            i
        } else {
            inside
        };
        if i < 4 {
            borders.get(at).copied().flatten()
        } else {
            None
        }
    })
}

/// A table style resolved through its `basedOn` chain.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableStyle {
    pub whole: Format,
    pub parts: Vec<(Part, Format)>,
}

impl TableStyle {
    /// A `w:style` of type table.
    pub fn parse(style: &Element) -> TableStyle {
        let parts = style
            .children_named(Ns::W, "tblStylePr")
            .filter_map(|e| {
                let name = e.attr(Ns::W, "type")?;
                let (_, part) = PARTS.iter().find(|(n, _)| *n == name)?;
                Some((*part, Format::parse(e)))
            })
            .collect();
        TableStyle {
            whole: Format::parse(style),
            parts,
        }
    }

    pub fn overlay(&self, over: &TableStyle) -> TableStyle {
        let mut parts = self.parts.clone();
        for (part, format) in &over.parts {
            match parts.iter_mut().find(|(p, _)| p == part) {
                Some((_, base)) => *base = base.overlay(format),
                None => parts.push((*part, format.clone())),
            }
        }
        TableStyle {
            whole: self.whole.overlay(&over.whole),
            parts,
        }
    }

    /// The formatting of the cell at `place` in a table with `columns`
    /// grid columns, from the parts `look` turns on. Its cell borders are
    /// resolved to the cell's four edges.
    fn cell(
        &self,
        look: u16,
        place: Place,
        span: usize,
        columns: usize,
        bands: (usize, usize),
    ) -> Format {
        let on = |bit: u16| look & bit != 0;
        let Place {
            row, rows, column, ..
        } = place;
        let (first_row, last_row) = (on(0x20) && row == 0, on(0x40) && row + 1 == rows);
        let (first_col, last_col) = (on(0x80) && place.first, on(0x100) && place.last);
        // Bands count from after a first row or column given its own format.
        let band = |at: usize, skip: bool, size: usize| {
            at.saturating_sub(usize::from(skip)) / size.max(1) % 2 == 0
        };
        let horz = (!on(0x200) && !first_row && !last_row).then(|| band(row, on(0x20), bands.0));
        let vert = (!on(0x400) && !first_col && !last_col && column + span <= columns)
            .then(|| band(column, on(0x80), bands.1));
        let outer = place.outer();
        let mut format = self.whole.clone();
        format.cell.borders = edges(&format.cell.borders, outer);
        for (_, part) in PARTS {
            let (applies, region) = match part {
                Part::Band1Vert => (vert == Some(true), [outer[0], true, outer[2], true]),
                Part::Band2Vert => (vert == Some(false), [outer[0], true, outer[2], true]),
                Part::Band1Horz => (horz == Some(true), [true, outer[1], true, outer[3]]),
                Part::Band2Horz => (horz == Some(false), [true, outer[1], true, outer[3]]),
                Part::FirstCol => (first_col, [outer[0], true, outer[2], true]),
                Part::LastCol => (last_col, [outer[0], true, outer[2], true]),
                Part::FirstRow => (first_row, [true, outer[1], true, outer[3]]),
                Part::LastRow => (last_row, [true, outer[1], true, outer[3]]),
                Part::NeCell => (first_row && last_col, [true; 4]),
                Part::NwCell => (first_row && first_col, [true; 4]),
                Part::SeCell => (last_row && last_col, [true; 4]),
                Part::SwCell => (last_row && first_col, [true; 4]),
            };
            if !applies {
                continue;
            }
            if let Some((_, f)) = self.parts.iter().find(|(p, _)| *p == part) {
                let mut f = f.clone();
                f.cell.borders = edges(&f.cell.borders, region);
                format = format.overlay(&f);
            }
        }
        format
    }
}

/// A border element: `nil` and `none` mean no border; `sz` is in eighths
/// of a point (§17.4.66).
fn border(e: &Element) -> Option<Border> {
    if matches!(e.val(), None | Some("nil" | "none")) {
        return None;
    }
    let width = e
        .attr(Ns::W, "sz")
        .and_then(number)
        .unwrap_or(4.0)
        .clamp(2.0, 96.0)
        / 8.0;
    let color = e
        .attr(Ns::W, "color")
        .and_then(hex_color)
        .unwrap_or([0, 0, 0]);
    Some(Border { width, color })
}

/// A table width measure (`w:w` with `w:type`), in points when in twips.
fn measure(e: &Element) -> Option<f32> {
    match e.attr(Ns::W, "type") {
        None | Some("dxa") => e.attr(Ns::W, "w").and_then(twips),
        _ => None,
    }
}

/// A fill (`w:shd`): the background, with a percentage pattern blended
/// in as the tint it shows (§17.18.78); other patterns show the background.
fn shading(e: &Element) -> Option<[u8; 3]> {
    let value = e.val().unwrap_or("clear");
    if value == "nil" {
        return None;
    }
    let fill = e.attr(Ns::W, "fill").and_then(hex_color);
    let percent = match value {
        "solid" => 100,
        _ => value
            .strip_prefix("pct")
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(0)
            .min(100),
    };
    if percent == 0 {
        return fill;
    }
    // An automatic pattern is black over an automatic (white) background.
    let color = e.attr(Ns::W, "color").and_then(hex_color).unwrap_or([0; 3]);
    let back = fill.unwrap_or([0xFF; 3]);
    Some(std::array::from_fn(|i| {
        let (c, b) = (
            u16::from(color.get(i).copied().unwrap_or(0)),
            u16::from(back.get(i).copied().unwrap_or(0)),
        );
        u8::try_from((c * percent + b * (100 - percent) + 50) / 100).unwrap_or(u8::MAX)
    }))
}

impl TableProps {
    fn parse(e: &Element) -> TableProps {
        let mut p = TableProps::default();
        for c in e.elements().filter(|c| c.ns == Ns::W) {
            match c.name.as_str() {
                "tblStyle" => p.style = c.val().map(str::to_string),
                "tblInd" => p.indent = measure(c),
                "jc" => {
                    p.align = Some(match c.val() {
                        Some("center") => Align::Center,
                        Some("right" | "end") => Align::Right,
                        _ => Align::Left,
                    })
                }
                "tblBorders" => p.borders = sides(c, border),
                "tblCellMar" => p.margins = margins(c),
                "shd" => p.shading = Some(shading(c)),
                "tblLook" => p.look = look(c),
                "tblStyleRowBandSize" => p.row_band = c.val().and_then(count),
                "tblStyleColBandSize" => p.column_band = c.val().and_then(count),
                _ => {}
            }
        }
        p
    }

    fn overlay(&self, over: &TableProps) -> TableProps {
        TableProps {
            style: over.style.clone().or_else(|| self.style.clone()),
            indent: over.indent.or(self.indent),
            align: over.align.or(self.align),
            borders: layered(self.borders, over.borders),
            margins: layered(self.margins, over.margins),
            shading: over.shading.or(self.shading),
            look: over.look.or(self.look),
            row_band: over.row_band.or(self.row_band),
            column_band: over.column_band.or(self.column_band),
        }
    }
}

fn count(value: &str) -> Option<usize> {
    value.trim().parse::<usize>().ok()
}

/// `w:tblLook`: a hex mask in `w:val`, or one attribute per part (§17.4.56).
fn look(e: &Element) -> Option<u16> {
    let mut mask = e
        .val()
        .and_then(|v| u16::from_str_radix(v.trim(), 16).ok())
        .unwrap_or(0);
    for (name, bit) in [
        ("firstRow", 0x20),
        ("lastRow", 0x40),
        ("firstColumn", 0x80),
        ("lastColumn", 0x100),
        ("noHBand", 0x200),
        ("noVBand", 0x400),
    ] {
        match e.attr(Ns::W, name) {
            Some("1" | "true" | "on") => mask |= bit,
            Some(_) => mask &= !bit,
            None => {}
        }
    }
    Some(mask)
}

impl CellProps {
    fn parse(e: &Element) -> CellProps {
        let mut p = CellProps::default();
        for c in e.elements().filter(|c| c.ns == Ns::W) {
            match c.name.as_str() {
                "gridSpan" => p.span = c.val().and_then(count).unwrap_or(1),
                "vMerge" => p.merge = Some(c.val() == Some("restart")),
                "hMerge" => p.merged_left = c.val() != Some("restart"),
                "tcBorders" => p.borders = sides(c, border),
                "shd" => p.shading = Some(shading(c)),
                "tcMar" => p.margins = margins(c),
                "vAlign" => {
                    p.valign = Some(match c.val() {
                        Some("center") => VAlign::Center,
                        Some("bottom") => VAlign::Bottom,
                        _ => VAlign::Top,
                    })
                }
                "tcW" => p.width = measure(c),
                _ => {}
            }
        }
        p
    }

    /// `over` on top: spans and merges are the cell's own, never a style's.
    fn overlay(&self, over: &CellProps) -> CellProps {
        CellProps {
            span: over.span,
            merge: over.merge,
            merged_left: over.merged_left,
            borders: layered(self.borders, over.borders),
            shading: over.shading.or(self.shading),
            margins: layered(self.margins, over.margins),
            valign: over.valign.or(self.valign),
            width: over.width.or(self.width),
        }
    }
}

impl RowProps {
    fn parse(tr: &Element) -> RowProps {
        let mut p = RowProps {
            skip: 0,
            height: RowHeight::Auto,
            header: false,
            cant_split: false,
        };
        let Some(trpr) = tr.child(Ns::W, "trPr") else {
            return p;
        };
        for c in trpr.elements().filter(|c| c.ns == Ns::W) {
            match c.name.as_str() {
                "gridBefore" => p.skip = c.val().and_then(count).unwrap_or(0),
                "trHeight" => {
                    let h = c.val().and_then(twips).unwrap_or(0.0).max(0.0);
                    p.height = match c.attr(Ns::W, "hRule") {
                        Some("exact") if h > 0.0 => RowHeight::Exact(h),
                        Some("auto") => RowHeight::Auto,
                        // Word reads a height without a rule as a minimum.
                        _ => RowHeight::AtLeast(h),
                    };
                }
                "tblHeader" => p.header = on_off(c),
                "cantSplit" => p.cant_split = on_off(c),
                _ => {}
            }
        }
        p
    }
}

/// Rows of a table, or cells of a row, through the content controls and
/// custom XML that may wrap them (§17.5).
fn collect<'e>(parent: &'e Element, name: &str, out: &mut Vec<&'e Element>) {
    for e in parent.elements() {
        match (e.ns, e.name.as_str()) {
            (Ns::W, n) if n == name => out.push(e),
            (Ns::W, "customXml") => collect(e, name, out),
            (Ns::W, "sdt") => {
                if let Some(content) = e.child(Ns::W, "sdtContent") {
                    collect(content, name, out);
                }
            }
            _ => {}
        }
    }
}

/// A row as written: its properties, and its cells with theirs; cells a
/// legacy horizontal merge continues are folded into the one before.
type RawRow<'e> = (RowProps, Vec<(&'e Element, CellProps)>);

fn raw_rows(tbl: &Element) -> Vec<RawRow<'_>> {
    let mut trs = Vec::new();
    collect(tbl, "tr", &mut trs);
    trs.iter()
        .map(|tr| {
            let mut tcs = Vec::new();
            collect(tr, "tc", &mut tcs);
            let mut cells: Vec<(&Element, CellProps)> = Vec::with_capacity(tcs.len());
            for tc in tcs {
                let mut props = tc
                    .child(Ns::W, "tcPr")
                    .map(CellProps::parse)
                    .unwrap_or_default();
                props.span = props.span.max(1);
                match cells.last_mut() {
                    Some((_, last)) if props.merged_left => last.span += props.span,
                    _ => cells.push((tc, props)),
                }
            }
            (RowProps::parse(tr), cells)
        })
        .collect()
}

/// Column widths from `w:tblGrid`; columns the grid lacks take a cell's
/// preferred width, or an inch.
fn grid_columns(tbl: &Element, rows: &[RawRow]) -> Vec<f32> {
    let mut columns: Vec<f32> = tbl
        .child(Ns::W, "tblGrid")
        .map(|g| {
            g.children_named(Ns::W, "gridCol")
                .map(|c| c.attr(Ns::W, "w").and_then(twips).unwrap_or(0.0).max(0.0))
                .collect()
        })
        .unwrap_or_default();
    let needed = rows
        .iter()
        .map(|(row, cells)| row.skip + cells.iter().map(|(_, c)| c.span).sum::<usize>())
        .max()
        .unwrap_or(0);
    while columns.len() < needed {
        let at = columns.len();
        let width = rows.iter().find_map(|(row, cells)| {
            let mut column = row.skip;
            cells.iter().find_map(|(_, c)| {
                let found = (column == at && c.span == 1).then_some(c.width).flatten();
                column += c.span;
                found
            })
        });
        columns.push(width.filter(|w| *w > 0.0).unwrap_or(72.0));
    }
    columns
}

/// Read a `w:tbl`, reading each cell's content with `content`. `legacy`
/// places it as before Word 2013: the first cell's text, not its border,
/// lines up with the indent.
pub fn read(
    tbl: &Element,
    styles: &Styles,
    legacy: bool,
    mut content: impl FnMut(&Element, CellStyle) -> Vec<Block>,
) -> Table {
    let direct = tbl
        .child(Ns::W, "tblPr")
        .map(TableProps::parse)
        .unwrap_or_default();
    let style = styles.table(direct.style.as_deref());
    let props = style.whole.table.overlay(&direct);
    // Without `w:tblLook`, bands only (§17.4.56).
    let look = props.look.unwrap_or(0);
    let bands = (props.row_band.unwrap_or(1), props.column_band.unwrap_or(1));
    let raw = raw_rows(tbl);
    let columns = grid_columns(tbl, &raw);
    let count = raw.len();
    let mut rows: Vec<Row> = Vec::with_capacity(count);
    // Vertical merges still open: their column, row and cell index.
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    for (r, (row, cells)) in raw.into_iter().enumerate() {
        let mut column = row.skip;
        let last = cells.len().saturating_sub(1);
        let mut out = Vec::with_capacity(cells.len());
        for (i, (tc, own)) in cells.into_iter().enumerate() {
            let span = own.span;
            let place = Place {
                row: r,
                rows: count,
                column,
                first: i == 0,
                last: i == last,
            };
            column += span;
            let format = style.cell(look, place, span, columns.len(), bands);
            let cell = format.cell.overlay(&own);
            let outer = place.outer();
            let borders: [Option<Border>; 4] = std::array::from_fn(|side| {
                let inside = if side % 2 == 0 { INSIDE_H } else { INSIDE_V };
                let at = if outer.get(side).copied().unwrap_or(true) {
                    side
                } else {
                    inside
                };
                let own = cell.borders.get(side).copied().flatten();
                own.or(props.borders.get(at).copied().flatten()).flatten()
            });
            let start = column - span;
            if own.merge == Some(false) {
                // Continues the merge above: the cell there covers this row,
                // and its bottom edge is this cell's.
                let above = open.iter().find(|(c, ..)| *c == start).copied();
                if let Some(target) =
                    above.and_then(|(_, row, index)| rows.get_mut(row)?.cells.get_mut(index))
                {
                    target.rows += 1;
                    target.borders.bottom = borders.get(BOTTOM).copied().flatten();
                    continue;
                }
            }
            open.retain(|(c, ..)| *c != start);
            if own.merge == Some(true) {
                open.push((start, r, out.len()));
            }
            let fill = cell.shading.or(props.shading).flatten();
            let margins = layered(props.margins, cell.margins);
            let margin = |side: usize, default: f32| {
                margins
                    .get(side)
                    .copied()
                    .flatten()
                    .unwrap_or(default)
                    .max(0.0)
            };
            let [top, left, bottom, right] = borders;
            out.push(Cell {
                column: start,
                span,
                rows: 1,
                blocks: content(
                    tc,
                    CellStyle {
                        para: format.para,
                        run: format.run,
                        fill,
                    },
                ),
                padding: Sides {
                    top: margin(TOP, 0.0),
                    right: margin(RIGHT, CELL_MARGIN),
                    bottom: margin(BOTTOM, 0.0),
                    left: margin(LEFT, CELL_MARGIN),
                },
                borders: Sides {
                    top,
                    right,
                    bottom,
                    left,
                },
                shading: fill,
                valign: cell.valign.unwrap_or(VAlign::Top),
            });
        }
        rows.push(Row {
            cells: out,
            height: row.height,
            header: row.header,
            cant_split: row.cant_split,
        });
    }
    share_edges(&mut rows);
    let align = props.align.unwrap_or(Align::Left);
    let mut indent = props.indent.unwrap_or(0.0);
    if legacy && align == Align::Left {
        let first = rows.first().and_then(|r| r.cells.first());
        indent -= first.map_or(CELL_MARGIN, |c| c.padding.left);
    }
    Table {
        columns,
        indent,
        align,
        rows,
    }
}

/// The border drawn where two cells meet: the wider, then the darker.
fn stronger(a: Option<Border>, b: Option<Border>) -> Option<Border> {
    let luma = |b: &Border| b.color.iter().map(|&c| u32::from(c)).sum::<u32>();
    match (a, b) {
        (Some(x), Some(y)) if y.width > x.width || (y.width == x.width && luma(&y) < luma(&x)) => {
            Some(y)
        }
        (Some(x), _) => Some(x),
        (None, y) => y,
    }
}

/// Give both cells along a shared edge the same border, resolved once
/// (§17.4.66), so that one doesn't paint half over the other.
fn share_edges(rows: &mut [Row]) {
    for row in rows.iter_mut() {
        for i in 1..row.cells.len() {
            if let Some([a, b]) = row.cells.get_mut(i - 1..=i) {
                if a.column + a.span == b.column {
                    let edge = stronger(a.borders.right, b.borders.left);
                    (a.borders.right, b.borders.left) = (edge, edge);
                }
            }
        }
    }
    for r in 0..rows.len() {
        let (upper, lower) = rows.split_at_mut(r + 1);
        let Some(row) = upper.last_mut() else {
            continue;
        };
        for cell in &mut row.cells {
            let Some(below) = lower.get_mut(cell.rows - 1) else {
                continue;
            };
            if let Some(next) = below
                .cells
                .iter_mut()
                .find(|c| c.column == cell.column && c.span == cell.span)
            {
                let edge = stronger(cell.borders.bottom, next.borders.top);
                (cell.borders.bottom, next.borders.top) = (edge, edge);
            }
        }
    }
}
