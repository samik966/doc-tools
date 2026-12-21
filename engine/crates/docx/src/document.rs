//! Walks `word/document.xml` and builds the typeset model, resolving every
//! paragraph's and run's formatting.

use crate::fonts::{family_for, font_name, FontTable, Theme};
use crate::numbering::{Numbering, Suffix};
use crate::styles::{twips, ParaProps, RunProps, Styles, TabKind};
use crate::table::{cell_borders, layered, CellProps, RowProps, TableProps};
use crate::xml::{Element, Ns};
use crate::Report;
use std::collections::HashMap;
use std::rc::Rc;
use typeset::font::{FaceId, Family};
use typeset::model::{
    Align, Block, Cell, Field, FieldKind, Inline, LineSpacing, Link, Merge, NumberFormat,
    PageNumbering, PageSetup, Paragraph, ParagraphStyle, PerPage, Row, RunStyle, Section,
    SectionStart, Sides, TabAlign, TabStop, Table, VAlign,
};

/// The largest first page number Word accepts.
const MAX_PAGE_NUMBER: u32 = 32767;

/// External hyperlink targets of a part, by relationship id.
pub type Hyperlinks = Vec<(String, String)>;

/// Parts the body refers to by relationship id.
#[derive(Debug, Default)]
pub struct Parts {
    /// Header and footer parts, by relationship id, with their own
    /// hyperlink targets.
    pub margins: Vec<(String, Element, Hyperlinks)>,
    /// The main part's hyperlink targets.
    pub hyperlinks: Hyperlinks,
    /// Even pages have their own headers and footers (`w:evenAndOddHeaders`).
    pub even_and_odd: bool,
    /// Tables placed as before Word 2013: cell text, not the left border,
    /// lines up with the indent.
    pub legacy_tables: bool,
}

/// Word's default cell margins: 0.075 inch left and right.
const CELL_MARGIN: f32 = 5.4;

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

/// A complex field being read.
#[derive(Debug, Default)]
struct OpenField {
    instr: String,
    /// Past `separate`: the result is showing.
    showing: bool,
    /// The result is replaced: by a live field, already written.
    replaced: bool,
    /// The link in effect before a `HYPERLINK` field.
    outer_link: Option<Option<usize>>,
}

/// What a field instruction does here.
enum Code {
    Field(Field),
    Link(Link),
}

/// A link to `uri`, to `anchor` in it, or to `anchor` in this document.
fn link(uri: Option<&str>, anchor: Option<&str>) -> Option<Link> {
    match (uri, anchor) {
        (Some(uri), Some(anchor)) => Some(Link::Uri(format!("{uri}#{anchor}"))),
        (Some(uri), None) => Some(Link::Uri(uri.to_string())),
        (None, Some(anchor)) => Some(Link::Anchor(anchor.to_string())),
        (None, None) => None,
    }
}

/// The words of a field instruction; a quoted string is one word.
fn field_words(instr: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut rest = instr.trim_start();
    while !rest.is_empty() {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        words.push(word);
        rest = after.trim_start();
    }
    words
}

/// Reads a field instruction such as `PAGE \* roman` or `HYPERLINK "url"`.
fn field_code(instr: &str) -> Option<Code> {
    let words = field_words(instr);
    let mut words = words.into_iter();
    let name = words.next()?.to_ascii_uppercase();
    let kind = match name.as_str() {
        "PAGE" => FieldKind::Page,
        "NUMPAGES" => FieldKind::Pages,
        "SECTIONPAGES" => FieldKind::SectionPages,
        "HYPERLINK" => {
            let (mut target, mut anchor) = (None, None);
            while let Some(word) = words.next() {
                match word {
                    "\\l" => anchor = words.next(),
                    // Switches with an argument: frame target and screen tip.
                    "\\t" | "\\o" => {
                        words.next();
                    }
                    w if w.starts_with('\\') => {}
                    w if target.is_none() && !w.is_empty() => target = Some(w),
                    _ => {}
                }
            }
            return link(target, anchor).map(Code::Link);
        }
        _ => return None,
    };
    let mut format = None;
    while let Some(word) = words.next() {
        if word == "\\*" {
            format = match words.next() {
                Some("roman") => Some(NumberFormat::LowerRoman),
                Some("ROMAN") => Some(NumberFormat::UpperRoman),
                Some("alphabetic") => Some(NumberFormat::LowerLetter),
                Some("ALPHABETIC") => Some(NumberFormat::UpperLetter),
                Some("Arabic" | "arabic") => Some(NumberFormat::Decimal),
                _ => format,
            };
        }
    }
    Some(Code::Field(Field { kind, format }))
}

/// Word's small capitals: lowercase letters as capitals at this size.
const SMALL_CAPS: f32 = 0.8;

pub struct Walker<'a> {
    pub styles: &'a Styles,
    pub theme: &'a Theme,
    pub fonts: &'a FontTable,
    pub tab_stop: f32,
    pub numbering: Numbering,
    pub report: Report,
    parts: &'a Parts,
    fields: Vec<OpenField>,
    sections: Vec<Section>,
    blocks: Vec<Block>,
    families: HashMap<String, Family>,
    links: Vec<Link>,
    /// The link the runs being read belong to.
    link: Option<usize>,
    /// Bookmarks waiting for the paragraph they mark.
    anchors: Vec<String>,
    /// Headers and footers in effect (default, first, even): a section
    /// without its own reference of a kind inherits the previous section's.
    headers: [Option<Rc<[Block]>>; 3],
    footers: [Option<Rc<[Block]>>; 3],
    /// Headers and footers read so far, by relationship id.
    read_margins: Vec<(String, Rc<[Block]>)>,
    /// Hyperlink targets of the part being read.
    hyperlinks: &'a [(String, String)],
    next_hyperlink: usize,
    /// Paragraph and run properties the table style gives the cell being
    /// read, and its fill.
    cell: (ParaProps, RunProps, Option<[u8; 3]>),
    /// Tables the walker is inside.
    depth: usize,
}

impl<'a> Walker<'a> {
    pub fn new(
        styles: &'a Styles,
        theme: &'a Theme,
        fonts: &'a FontTable,
        numbering: Numbering,
        tab_stop: f32,
        parts: &'a Parts,
    ) -> Self {
        Walker {
            styles,
            theme,
            fonts,
            tab_stop,
            numbering,
            report: Report::default(),
            parts,
            fields: Vec::new(),
            sections: Vec::new(),
            blocks: Vec::new(),
            families: HashMap::new(),
            links: Vec::new(),
            link: None,
            anchors: Vec::new(),
            headers: [None, None, None],
            footers: [None, None, None],
            read_margins: Vec::new(),
            hyperlinks: &parts.hyperlinks,
            next_hyperlink: 0,
            cell: Default::default(),
            depth: 0,
        }
    }

    /// Walk the body; returns the sections and the links they use.
    pub fn body(mut self, body: &Element) -> (Vec<Section>, Vec<Link>, Report) {
        self.blocks_of(body);
        // The body's own sectPr describes the last section. A section break
        // in the last paragraph leaves it empty: nothing to lay out.
        if !(self.blocks.is_empty() && !self.sections.is_empty()) {
            let last = body.child(Ns::W, "sectPr");
            self.end_section(last);
        }
        (self.sections, self.links, self.report)
    }

    fn end_section(&mut self, sect: Option<&Element>) {
        let (mut section, title_page) = section_setup(sect, self.tab_stop);
        section.blocks = std::mem::take(&mut self.blocks);
        section.headers = self.margins(sect, "headerReference", title_page, true);
        section.footers = self.margins(sect, "footerReference", title_page, false);
        self.sections.push(section);
    }

    /// A section's headers or footers: its own references, else those in effect.
    fn margins(
        &mut self,
        sect: Option<&Element>,
        reference: &str,
        title_page: bool,
        headers: bool,
    ) -> PerPage<Rc<[Block]>> {
        let references: Vec<(usize, String)> = sect
            .into_iter()
            .flat_map(|s| s.children_named(Ns::W, reference))
            .filter_map(|r| {
                let slot = match r.attr(Ns::W, "type") {
                    Some("first") => 1,
                    Some("even") => 2,
                    _ => 0,
                };
                Some((slot, r.attr(Ns::R, "id")?.to_string()))
            })
            .collect();
        for (slot, id) in references {
            let blocks = self.margin(&id);
            let current = if headers {
                &mut self.headers
            } else {
                &mut self.footers
            };
            if let Some(entry) = current.get_mut(slot) {
                *entry = Some(blocks);
            }
        }
        let [default, first, even] = if headers {
            &self.headers
        } else {
            &self.footers
        };
        PerPage {
            default: default.clone().unwrap_or_default(),
            first: title_page.then(|| first.clone().unwrap_or_default()),
            even: self
                .parts
                .even_and_odd
                .then(|| even.clone().unwrap_or_default()),
        }
    }

    /// The blocks of the header or footer part with relationship `id`.
    fn margin(&mut self, id: &str) -> Rc<[Block]> {
        if let Some((_, blocks)) = self.read_margins.iter().find(|(i, _)| i == id) {
            return blocks.clone();
        }
        let parts = self.parts;
        let Some((_, root, hyperlinks)) = parts.margins.iter().find(|(i, ..)| i == id) else {
            return Rc::default();
        };
        // The part is read on its own: nothing open in the body carries over.
        let body = (
            std::mem::take(&mut self.blocks),
            std::mem::take(&mut self.anchors),
            std::mem::take(&mut self.fields),
            self.link.take(),
            std::mem::replace(&mut self.hyperlinks, hyperlinks),
            std::mem::take(&mut self.next_hyperlink),
        );
        self.blocks_of(root);
        let blocks: Rc<[Block]> = std::mem::replace(&mut self.blocks, body.0).into();
        (self.anchors, self.fields, self.link) = (body.1, body.2, body.3);
        (self.hyperlinks, self.next_hyperlink) = (body.4, body.5);
        self.read_margins.push((id.to_string(), blocks.clone()));
        blocks
    }

    /// The external target of relationship `id` of the part being read,
    /// searched from after the last found: Word lists them in document order.
    fn hyperlink(&mut self, id: &str) -> Option<&'a str> {
        let list = self.hyperlinks;
        let n = list.len();
        let at = (0..n)
            .map(|k| (self.next_hyperlink + k) % n)
            .find(|&i| list.get(i).is_some_and(|(i, _)| i == id))?;
        self.next_hyperlink = at + 1;
        list.get(at).map(|(_, uri)| uri.as_str())
    }

    /// The index of `link` in the document's links, added if new.
    /// Repeats are kept, except one right after another: a search for
    /// earlier ones would be quadratic, and areas refer to links by index.
    fn link_index(&mut self, link: Link) -> usize {
        if self.links.last() != Some(&link) {
            self.links.push(link);
        }
        self.links.len() - 1
    }

    fn blocks_of(&mut self, parent: &Element) {
        for e in parent.elements() {
            match (e.ns, e.name.as_str()) {
                (Ns::W, "p") => {
                    let paragraph = self.paragraph(e);
                    self.blocks.push(Block::Paragraph(paragraph));
                    // Sections end only in the body, never in a cell.
                    let sect = e.child(Ns::W, "pPr").and_then(|p| p.child(Ns::W, "sectPr"));
                    if let Some(sect) = sect.filter(|_| self.depth == 0) {
                        self.end_section(Some(sect));
                    }
                }
                (Ns::W, "tbl") => {
                    let table = self.table(e);
                    self.blocks.push(Block::Table(table));
                }
                (Ns::W, "sdt") => {
                    if let Some(content) = e.child(Ns::W, "sdtContent") {
                        self.blocks_of(content);
                    }
                }
                (Ns::W, "customXml" | "ins" | "moveTo") => self.blocks_of(e),
                (Ns::W, "del" | "moveFrom") => self.deleted(e),
                (Ns::Mc, "AlternateContent") => {
                    if let Some(branch) = alternate(e) {
                        self.blocks_of(branch);
                    }
                }
                (Ns::M, "oMathPara") => self.report.equations += 1,
                (Ns::W, "bookmarkStart") => self.bookmark(e),
                _ => {}
            }
        }
    }

    fn bookmark(&mut self, e: &Element) {
        if let Some(name) = e.attr(Ns::W, "name").filter(|n| *n != "_GoBack") {
            self.anchors.push(name.to_string());
        }
    }

    fn table(&mut self, tbl: &Element) -> Table {
        let direct = tbl
            .child(Ns::W, "tblPr")
            .map(TableProps::parse)
            .unwrap_or_default();
        let style = self.styles.table(direct.style.as_deref());
        let props = style.whole.table.overlay(&direct);
        // Without `w:tblLook`, bands only (§17.4.56).
        let look = props.look.unwrap_or(0);
        let bands = (props.row_band.unwrap_or(1), props.column_band.unwrap_or(1));
        let mut columns: Vec<f32> = tbl
            .child(Ns::W, "tblGrid")
            .map(|g| {
                g.children_named(Ns::W, "gridCol")
                    .map(|c| c.attr(Ns::W, "w").and_then(twips).unwrap_or(0.0).max(0.0))
                    .collect()
            })
            .unwrap_or_default();
        let mut trs = Vec::new();
        collect(tbl, "tr", &mut trs);
        let rows: Vec<(RowProps, Vec<(&Element, CellProps)>)> = trs
            .iter()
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
                        // A legacy horizontal merge widens the cell it continues.
                        Some((_, last)) if props.merged_left => last.span += props.span,
                        _ => cells.push((tc, props)),
                    }
                }
                (RowProps::parse(tr), cells)
            })
            .collect();
        // Columns the grid lacks take a cell's preferred width, or an inch.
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
        let count = rows.len();
        let mut out = Vec::with_capacity(count);
        for (r, (row, cells)) in rows.into_iter().enumerate() {
            let mut column = row.skip;
            let mut row_cells = Vec::with_capacity(cells.len());
            for (tc, own) in cells {
                let format = style.cell(look, (r, count), (column, needed), bands);
                let cell = format.cell.overlay(&own);
                let span = own.span;
                // Top, left, bottom, right.
                let margins = layered(props.margins, cell.margins);
                let margin = |side: usize, default: f32| {
                    margins
                        .get(side)
                        .copied()
                        .flatten()
                        .unwrap_or(default)
                        .max(0.0)
                };
                let shading = cell.shading.or(props.shading).flatten();
                let blocks = if own.merge == Merge::Continue {
                    Vec::new()
                } else {
                    let outer = (
                        std::mem::take(&mut self.blocks),
                        std::mem::replace(&mut self.cell, (format.para, format.run, shading)),
                    );
                    self.depth += 1;
                    self.blocks_of(tc);
                    self.depth -= 1;
                    self.cell = outer.1;
                    std::mem::replace(&mut self.blocks, outer.0)
                };
                row_cells.push(Cell {
                    span,
                    merge: own.merge,
                    blocks,
                    padding: Sides {
                        top: margin(0, 0.0),
                        right: margin(3, CELL_MARGIN),
                        bottom: margin(2, 0.0),
                        left: margin(1, CELL_MARGIN),
                    },
                    borders: cell_borders(
                        &props.borders,
                        &cell.borders,
                        (r == 0, column == 0),
                        (r + 1 == count, column + span >= needed),
                    ),
                    shading,
                    valign: cell.valign.unwrap_or(VAlign::Top),
                });
                column += span;
            }
            out.push(Row {
                cells: row_cells,
                skip: row.skip,
                height: row.height,
                header: row.header,
                cant_split: row.cant_split,
            });
        }
        let align = props.align.unwrap_or(Align::Left);
        let mut indent = props.indent.unwrap_or(0.0);
        // As LibreOffice does, nested tables stay where their indent puts them.
        if self.parts.legacy_tables && align == Align::Left && self.depth == 0 {
            let first = out.first().and_then(|r| r.cells.first());
            indent -= first.map_or(CELL_MARGIN, |c| c.padding.left);
        }
        Table {
            columns,
            indent,
            align,
            rows: out,
        }
    }

    fn paragraph(&mut self, p: &Element) -> Paragraph {
        let ppr = p.child(Ns::W, "pPr");
        let direct = ppr.map(ParaProps::parse).unwrap_or_default();
        let base = self.styles.paragraph(&direct, &self.cell.0);
        let list = base
            .num_id
            .clone()
            .filter(|id| id != "0")
            .map(|id| (id, base.level.unwrap_or(0)));
        let level = list
            .as_ref()
            .and_then(|(id, l)| self.numbering.level(id, *l))
            .cloned();
        let resolved = match &level {
            Some(level) => self
                .styles
                .paragraph_in_list(&direct, &level.para, &self.cell.0),
            None => base,
        };
        let mark_direct = ppr
            .and_then(|p| p.child(Ns::W, "rPr"))
            .map(RunProps::parse)
            .unwrap_or_default();
        let mark = self.styles.run(&direct, None, &mark_direct, &self.cell.1);
        let mut inlines = Vec::new();
        if let (Some((id, l)), Some(level)) = (&list, &level) {
            if let Some(label) = self.numbering.next(id, *l) {
                if level.unsupported {
                    self.report.number_formats += 1;
                }
                let mut props = self.styles.run(
                    &direct,
                    None,
                    &mark_direct.overlay(&level.run),
                    &self.cell.1,
                );
                let font = font_name(props.font.as_ref(), self.theme).to_string();
                let text = if is_symbol_font(&font) {
                    // Symbol-font bullets are drawn as their Unicode
                    // equivalents in the paragraph's font.
                    props.font = mark.font.clone();
                    symbol_text(&font, &label.text)
                } else {
                    label.text
                };
                // A hidden label still counts, but takes no room.
                if props.vanish != Some(true) {
                    let style = self.run_style(&props);
                    self.text(&text, &props, &style, &mut inlines);
                    match label.suffix {
                        Suffix::Tab => inlines.push(Inline::Tab(style)),
                        Suffix::Space => self.text(" ", &props, &style, &mut inlines),
                        Suffix::Nothing => {}
                    }
                }
            }
        }
        self.inlines(p, &direct, &mut inlines);
        let tabs = resolved
            .tabs
            .iter()
            .filter_map(|t| {
                let align = match t.kind {
                    TabKind::Left => TabAlign::Left,
                    TabKind::Center => TabAlign::Center,
                    TabKind::Right => TabAlign::Right,
                    TabKind::Decimal => TabAlign::Decimal,
                    TabKind::Clear => return None,
                };
                Some(TabStop {
                    pos: t.pos,
                    align,
                    leader: t.leader,
                })
            })
            .collect();
        Paragraph {
            style: ParagraphStyle {
                align: resolved.align.unwrap_or(Align::Left),
                indent_left: resolved.indent_left.unwrap_or(0.0),
                indent_right: resolved.indent_right.unwrap_or(0.0),
                first_line: resolved.first_line.unwrap_or(0.0),
                space_before: resolved.space_before.unwrap_or(0.0),
                space_after: resolved.space_after.unwrap_or(0.0),
                line: resolved.line.unwrap_or(LineSpacing::Multiple(1.0)),
                contextual_spacing: resolved.contextual_spacing.unwrap_or(false),
                style_id: self.styles.paragraph_style(&direct).map(str::to_string),
                page_break_before: resolved.page_break_before.unwrap_or(false),
                // On unless turned off: Word writes it only to disable it.
                widow_control: resolved.widow_control.unwrap_or(true),
                keep_next: resolved.keep_next.unwrap_or(false),
                keep_lines: resolved.keep_lines.unwrap_or(false),
                tabs,
            },
            inlines,
            mark: self.run_style(&mark),
            outline: resolved.outline.filter(|l| *l < 9),
            anchors: std::mem::take(&mut self.anchors),
        }
    }

    fn inlines(&mut self, parent: &Element, para: &ParaProps, out: &mut Vec<Inline>) {
        for e in parent.elements() {
            match (e.ns, e.name.as_str()) {
                (Ns::W, "r") => self.run(e, para, out),
                (Ns::W, "hyperlink") => {
                    let anchor = e.attr(Ns::W, "anchor");
                    let uri = e.attr(Ns::R, "id").and_then(|id| self.hyperlink(id));
                    let target = link(uri, anchor);
                    let outer = self.link;
                    if let Some(target) = target {
                        self.link = Some(self.link_index(target));
                    }
                    self.inlines(e, para, out);
                    self.link = outer;
                }
                (Ns::W, "fldSimple") => match e.attr(Ns::W, "instr").and_then(field_code) {
                    Some(Code::Field(field)) => {
                        let rpr = e
                            .child(Ns::W, "r")
                            .and_then(|r| r.child(Ns::W, "rPr"))
                            .map(RunProps::parse)
                            .unwrap_or_default();
                        let props = self.styles.run(para, None, &rpr, &self.cell.1);
                        let live = self.fields.iter().all(|f| f.showing && !f.replaced);
                        if live && props.vanish != Some(true) {
                            out.push(Inline::Field(field, self.run_style(&props)));
                        }
                    }
                    Some(Code::Link(target)) => {
                        let outer = self.link;
                        self.link = Some(self.link_index(target));
                        self.inlines(e, para, out);
                        self.link = outer;
                    }
                    None => self.inlines(e, para, out),
                },
                (Ns::W, "bookmarkStart") => self.bookmark(e),
                (Ns::W, "ins" | "moveTo" | "smartTag" | "customXml" | "dir" | "bdo") => {
                    self.inlines(e, para, out);
                }
                (Ns::W, "del" | "moveFrom") => self.deleted(e),
                (Ns::W, "sdt") => {
                    if let Some(content) = e.child(Ns::W, "sdtContent") {
                        self.inlines(content, para, out);
                    }
                }
                (Ns::Mc, "AlternateContent") => {
                    if let Some(branch) = alternate(e) {
                        self.inlines(branch, para, out);
                    }
                }
                (Ns::M, "oMath" | "oMathPara") => self.report.equations += 1,
                _ => {}
            }
        }
    }

    fn run(&mut self, r: &Element, para: &ParaProps, out: &mut Vec<Inline>) {
        let rpr = r.child(Ns::W, "rPr");
        let direct = rpr.map(RunProps::parse).unwrap_or_default();
        let character = rpr
            .and_then(|p| p.child(Ns::W, "rStyle"))
            .and_then(Element::val);
        let props = self.styles.run(para, character, &direct, &self.cell.1);
        let hidden = props.vanish == Some(true);
        let mut style = self.run_style(&props);
        for e in r.elements().filter(|e| e.ns == Ns::W || e.ns == Ns::Mc) {
            if e.is(Ns::W, "fldChar") {
                self.field_char(e, Some((&props, &style, &mut *out)));
                // A HYPERLINK field starts or ends here.
                style.link = self.link;
                continue;
            }
            if e.is(Ns::W, "instrText") {
                if let Some(field) = self.fields.last_mut().filter(|f| !f.showing) {
                    field.instr.push_str(&e.text());
                }
                continue;
            }
            if self.fields.iter().any(|f| !f.showing || f.replaced) {
                continue; // field instructions, or a result shown live instead
            }
            match e.name.as_str() {
                "drawing" | "pict" | "object" => self.report.pictures += 1,
                "AlternateContent" => self.report.pictures += 1,
                "footnoteReference" | "endnoteReference" => self.report.footnotes += 1,
                _ if hidden => {}
                "t" => self.text(&e.text(), &props, &style, out),
                "tab" | "ptab" => out.push(Inline::Tab(style.clone())),
                "br" => out.push(match e.attr(Ns::W, "type") {
                    Some("page") => Inline::PageBreak,
                    _ => Inline::LineBreak,
                }),
                "cr" => out.push(Inline::LineBreak),
                "noBreakHyphen" => self.text("\u{2011}", &props, &style, out),
                "softHyphen" => self.text("\u{AD}", &props, &style, out),
                "sym" => {
                    if let Some(ch) = e
                        .attr(Ns::W, "char")
                        .and_then(|c| u32::from_str_radix(c, 16).ok())
                        .and_then(|c| symbol(e.attr(Ns::W, "font"), c))
                    {
                        self.text(&ch.to_string(), &props, &style, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// A complex field's begin, separate or end mark. `run` is where a
    /// live field is written; deleted content has none.
    fn field_char(&mut self, e: &Element, run: Option<(&RunProps, &RunStyle, &mut Vec<Inline>)>) {
        match e.attr(Ns::W, "fldCharType") {
            Some("begin") => self.fields.push(OpenField::default()),
            Some(kind @ ("separate" | "end")) => {
                let Some(mut field) = self.fields.pop() else {
                    return;
                };
                // A field inside another's instructions is part of them.
                let live = self.fields.iter().all(|f| f.showing && !f.replaced);
                if !field.showing {
                    field.showing = true;
                    match field_code(&field.instr).filter(|_| live) {
                        Some(Code::Field(live)) => {
                            if let Some((props, style, out)) = run {
                                if props.vanish != Some(true) {
                                    out.push(Inline::Field(live, style.clone()));
                                }
                            }
                            field.replaced = true;
                        }
                        Some(Code::Link(target)) => {
                            field.outer_link = Some(self.link);
                            self.link = Some(self.link_index(target));
                        }
                        None => {}
                    }
                }
                if kind == "separate" {
                    self.fields.push(field);
                } else if let Some(outer) = field.outer_link {
                    self.link = outer;
                }
            }
            _ => {}
        }
    }

    /// Deleted content shows nothing, but a field can start before it and
    /// end inside it: its marks still count.
    fn deleted(&mut self, parent: &Element) {
        for e in parent.elements() {
            if e.is(Ns::W, "fldChar") {
                self.field_char(e, None);
            } else {
                self.deleted(e);
            }
        }
    }

    /// Text in a run, with capitals applied.
    fn text(&mut self, text: &str, props: &RunProps, style: &RunStyle, out: &mut Vec<Inline>) {
        if props.caps == Some(true) {
            out.push(Inline::Text(text.to_uppercase(), style.clone()));
        } else if props.small_caps == Some(true) {
            let small = RunStyle {
                size: style.size * SMALL_CAPS,
                ..style.clone()
            };
            let mut part = String::new();
            let mut lower = None;
            for ch in text.chars() {
                let is_lower = ch.is_lowercase();
                if lower.is_some_and(|l| l != is_lower) {
                    out.push(Inline::Text(
                        std::mem::take(&mut part),
                        if lower == Some(true) {
                            small.clone()
                        } else {
                            style.clone()
                        },
                    ));
                }
                lower = Some(is_lower);
                part.extend(ch.to_uppercase());
            }
            if !part.is_empty() {
                out.push(Inline::Text(
                    part,
                    if lower == Some(true) {
                        small
                    } else {
                        style.clone()
                    },
                ));
            }
        } else {
            out.push(Inline::Text(text.to_string(), style.clone()));
        }
    }

    fn family(&mut self, name: &str) -> Family {
        if let Some(&family) = self.families.get(name) {
            return family;
        }
        let (family, exact) = family_for(name, self.fonts);
        if !exact {
            self.report.substitutions.push((name.to_string(), family));
        }
        self.families.insert(name.to_string(), family);
        family
    }

    fn run_style(&mut self, props: &RunProps) -> RunStyle {
        let name = font_name(props.font.as_ref(), self.theme).to_string();
        let background = props.highlight.flatten().or(props.shading.flatten());
        // Automatic colour is white on a dark background (BT.601 luma).
        let auto = match background.or(self.cell.2) {
            Some([r, g, b])
                if 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) < 128_000 =>
            {
                [0xFF; 3]
            }
            _ => [0, 0, 0],
        };
        RunStyle {
            face: FaceId {
                family: self.family(&name),
                bold: props.bold == Some(true),
                italic: props.italic == Some(true),
            },
            size: props.size.unwrap_or(10.0).clamp(1.0, 1638.0),
            color: props.color.flatten().unwrap_or(auto),
            underline: props.underline == Some(true),
            strike: props.strike == Some(true),
            baseline: props.baseline.unwrap_or(typeset::model::Baseline::Normal),
            background,
            char_spacing: props.spacing.unwrap_or(0.0),
            link: self.link,
        }
    }
}

/// The branch of `mc:AlternateContent` to read: the fallback, written for
/// readers that don't know the newer markup.
fn alternate(e: &Element) -> Option<&Element> {
    e.child(Ns::Mc, "Fallback")
        .or_else(|| e.child(Ns::Mc, "Choice"))
}

/// Fonts whose characters sit in the private use area (U+F020–U+F0FF).
fn is_symbol_font(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "symbol" | "wingdings" | "wingdings 2" | "wingdings 3" | "webdings"
    )
}

/// Text in a symbol font as Unicode. Symbol characters (the private use
/// area and the upper half of the code page) without an equivalent become
/// bullets; others, such as the digits of a number, stay as they are.
fn symbol_text(font: &str, text: &str) -> String {
    text.chars()
        .map(|ch| match u32::from(ch) {
            0x80..=0xFF | 0xF000..=0xF0FF => symbol(Some(font), u32::from(ch)).unwrap_or('•'),
            _ => ch,
        })
        .collect()
}

/// A `w:sym` character from a symbol font, where Unicode has it.
fn symbol(font: Option<&str>, code: u32) -> Option<char> {
    let code = code & 0xFF;
    match (font?.to_ascii_lowercase().as_str(), code) {
        ("symbol", 0xB7) | ("wingdings", 0x9F | 0x6C) => Some('•'),
        ("wingdings", 0xA7 | 0x6E) => Some('▪'),
        ("wingdings", 0xA1) => Some('○'),
        ("symbol", 0x2D) => Some('−'),
        ("symbol", 0xB4) => Some('×'),
        ("symbol", 0xB8) => Some('÷'),
        ("symbol", 0xAE) => Some('→'),
        _ => None,
    }
}

/// A section without its content: page size, margins, how it starts and
/// numbers its pages, from a `w:sectPr`; and whether its first page has its
/// own header and footer.
fn section_setup(sect: Option<&Element>, tab_stop: f32) -> (Section, bool) {
    let mut page = PageSetup {
        tab_stop,
        ..PageSetup::default()
    };
    let Some(sect) = sect else {
        return (Section::new(page, Vec::new()), false);
    };
    let attr =
        |e: Option<&Element>, name: &str| e.and_then(|e| e.attr(Ns::W, name)).and_then(twips);
    let size = sect.child(Ns::W, "pgSz");
    page.width = attr(size, "w").filter(|w| *w >= 72.0).unwrap_or(page.width);
    page.height = attr(size, "h")
        .filter(|h| *h >= 72.0)
        .unwrap_or(page.height);
    let margins = sect.child(Ns::W, "pgMar");
    // A negative top or bottom margin is kept even under a taller header or footer.
    let top = attr(margins, "top");
    let bottom = attr(margins, "bottom");
    page.top = top.map_or(page.top, f32::abs);
    page.bottom = bottom.map_or(page.bottom, f32::abs);
    page.top_fixed = top.is_some_and(f32::is_sign_negative);
    page.bottom_fixed = bottom.is_some_and(f32::is_sign_negative);
    page.left = attr(margins, "left")
        .or(attr(margins, "start"))
        .unwrap_or(page.left)
        + attr(margins, "gutter").unwrap_or(0.0);
    page.right = attr(margins, "right")
        .or(attr(margins, "end"))
        .unwrap_or(page.right);
    page.header =
        attr(margins, "header").map_or(page.header, |h| h.max(0.0).min(page.height / 3.0));
    page.footer =
        attr(margins, "footer").map_or(page.footer, |f| f.max(0.0).min(page.height / 3.0));
    // Margins that leave no room for text are ignored.
    if page.left + page.right > page.width - 36.0 {
        (page.left, page.right) = (72.0f32.min(page.width / 4.0), 72.0f32.min(page.width / 4.0));
    }
    if page.top + page.bottom > page.height - 36.0 {
        (page.top, page.bottom) = (
            72.0f32.min(page.height / 4.0),
            72.0f32.min(page.height / 4.0),
        );
    }
    let start = match sect.child(Ns::W, "type").and_then(Element::val) {
        Some("continuous") => SectionStart::Continuous,
        Some("oddPage") => SectionStart::OddPage,
        Some("evenPage") => SectionStart::EvenPage,
        _ => SectionStart::NewPage,
    };
    let numbers = sect.child(Ns::W, "pgNumType");
    let numbering = PageNumbering {
        start: numbers
            .and_then(|n| n.attr(Ns::W, "start"))
            .and_then(|v| v.trim().parse::<u32>().ok())
            // Word's largest page number; larger ones are file damage.
            .map(|n| n.min(MAX_PAGE_NUMBER)),
        format: match numbers.and_then(|n| n.attr(Ns::W, "fmt")) {
            Some("lowerRoman") => NumberFormat::LowerRoman,
            Some("upperRoman") => NumberFormat::UpperRoman,
            Some("lowerLetter") => NumberFormat::LowerLetter,
            Some("upperLetter") => NumberFormat::UpperLetter,
            _ => NumberFormat::Decimal,
        },
    };
    let title_page = sect
        .child(Ns::W, "titlePg")
        .is_some_and(crate::styles::on_off);
    let section = Section {
        start,
        numbering,
        ..Section::new(page, Vec::new())
    };
    (section, title_page)
}
