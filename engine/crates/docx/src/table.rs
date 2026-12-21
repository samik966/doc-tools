//! Table, row and cell properties (§17.4), and table styles with their
//! conditional formatting for the first and last rows and columns, banded
//! rows and columns, and corner cells (§17.7.6).

use crate::styles::{hex_color, number, twips, ParaProps, RunProps};
use crate::xml::{Element, Ns};
use typeset::model::{Align, Border, Merge, RowHeight, Sides, VAlign};

/// A border as written: `Some(None)` turns an inherited one off.
type Edge = Option<Option<Border>>;

/// Sides by index, as Word names them in borders and margins; tables add
/// the borders between rows and between columns.
const TOP: usize = 0;
const LEFT: usize = 1;
const BOTTOM: usize = 2;
const RIGHT: usize = 3;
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
pub fn layered<T: Copy, const N: usize>(
    base: [Option<T>; N],
    over: [Option<T>; N],
) -> [Option<T>; N] {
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
    pub merge: Merge,
    /// A legacy horizontal merge continued from the cell before.
    pub merged_left: bool,
    pub borders: [Edge; 4],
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
    pub fn parse(e: &Element) -> Format {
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

    pub fn overlay(&self, over: &Format) -> Format {
        Format {
            para: self.para.overlay(&over.para),
            run: self.run.overlay(&over.run),
            table: self.table.overlay(&over.table),
            cell: self.cell.overlay(&over.cell),
        }
    }
}

/// Parts of a table a style formats on their own, in the order they apply.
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

impl Part {
    pub fn parse(name: &str) -> Option<Part> {
        Some(match name {
            "band1Vert" => Part::Band1Vert,
            "band2Vert" => Part::Band2Vert,
            "band1Horz" => Part::Band1Horz,
            "band2Horz" => Part::Band2Horz,
            "firstCol" => Part::FirstCol,
            "lastCol" => Part::LastCol,
            "firstRow" => Part::FirstRow,
            "lastRow" => Part::LastRow,
            "neCell" => Part::NeCell,
            "nwCell" => Part::NwCell,
            "seCell" => Part::SeCell,
            "swCell" => Part::SwCell,
            _ => return None,
        })
    }
}

/// A table style resolved through its `basedOn` chain.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableStyle {
    pub whole: Format,
    pub parts: Vec<(Part, Format)>,
}

impl TableStyle {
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

    /// The formatting of the cell at `row`, `column` of a `rows` by
    /// `columns` table, with the parts `look` turns on.
    pub fn cell(
        &self,
        look: u16,
        (row, rows): (usize, usize),
        (column, columns): (usize, usize),
        bands: (usize, usize),
    ) -> Format {
        let on = |bit: u16| look & bit != 0;
        let (first_row, last_row) = (on(0x20) && row == 0, on(0x40) && row + 1 == rows);
        let (first_col, last_col) = (on(0x80) && column == 0, on(0x100) && column + 1 == columns);
        // Bands count from after a first row or column given its own format.
        let band =
            |at: usize, skip: bool, size: usize| (at - usize::from(skip)) / size.max(1) % 2 == 0;
        let horz = (!on(0x200) && !first_row && !last_row).then(|| band(row, on(0x20), bands.0));
        let vert = (!on(0x400) && !first_col && !last_col).then(|| band(column, on(0x80), bands.1));
        let applies = |part: Part| match part {
            Part::Band1Vert => vert == Some(true),
            Part::Band2Vert => vert == Some(false),
            Part::Band1Horz => horz == Some(true),
            Part::Band2Horz => horz == Some(false),
            Part::FirstCol => first_col,
            Part::LastCol => last_col,
            Part::FirstRow => first_row,
            Part::LastRow => last_row,
            Part::NeCell => first_row && last_col,
            Part::NwCell => first_row && first_col,
            Part::SeCell => last_row && last_col,
            Part::SwCell => last_row && first_col,
        };
        let mut format = self.whole.clone();
        let order = [
            Part::Band1Vert,
            Part::Band2Vert,
            Part::Band1Horz,
            Part::Band2Horz,
            Part::FirstCol,
            Part::LastCol,
            Part::FirstRow,
            Part::LastRow,
            Part::NeCell,
            Part::NwCell,
            Part::SeCell,
            Part::SwCell,
        ];
        for part in order.into_iter().filter(|p| applies(*p)) {
            if let Some((_, f)) = self.parts.iter().find(|(p, _)| *p == part) {
                format = format.overlay(f);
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

fn shading(e: &Element) -> Option<[u8; 3]> {
    match e.val() {
        Some("solid") => e
            .attr(Ns::W, "color")
            .and_then(hex_color)
            .or(Some([0, 0, 0])),
        Some("nil") => None,
        _ => e.attr(Ns::W, "fill").and_then(hex_color),
    }
}

impl TableProps {
    pub fn parse(e: &Element) -> TableProps {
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

    pub fn overlay(&self, over: &TableProps) -> TableProps {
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
    pub fn parse(e: &Element) -> CellProps {
        let mut p = CellProps::default();
        for c in e.elements().filter(|c| c.ns == Ns::W) {
            match c.name.as_str() {
                "gridSpan" => p.span = c.val().and_then(count).unwrap_or(1),
                "vMerge" => {
                    p.merge = match c.val() {
                        Some("restart") => Merge::Start,
                        _ => Merge::Continue,
                    }
                }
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
    pub fn overlay(&self, over: &CellProps) -> CellProps {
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
    pub fn parse(tr: &Element) -> RowProps {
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
                "tblHeader" => p.header = crate::styles::on_off(c),
                "cantSplit" => p.cant_split = crate::styles::on_off(c),
                _ => {}
            }
        }
        p
    }
}

/// The edges of a cell: its own, else the table's by its place in the
/// grid (outer edges, or the borders between rows and columns).
pub fn cell_borders(
    table: &[Edge; 6],
    cell: &[Edge; 4],
    first: (bool, bool),
    last: (bool, bool),
) -> Sides<Option<Border>> {
    let pick = |side: usize, outer: bool, inside: usize| {
        let own = cell.get(side).copied().flatten();
        let at = if outer { side } else { inside };
        own.or(table.get(at).copied().flatten()).flatten()
    };
    Sides {
        top: pick(TOP, first.0, 4),
        left: pick(LEFT, first.1, 5),
        bottom: pick(BOTTOM, last.0, 4),
        right: pick(RIGHT, last.1, 5),
    }
}
