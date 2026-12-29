//! Walks `word/document.xml` and builds the typeset model, resolving every
//! paragraph's and run's formatting.

use crate::drawing::{self, Drawn, Place};
use crate::fonts::{family_for, font_name, FontTable, Theme};
use crate::notes::NoteNumbering;
use crate::numbering::{number_format, Numbering, Suffix};
use crate::styles::{twips, ParaProps, RunProps, Styles, TabKind};
use crate::table::{self, CellStyle};
use crate::xml::{Element, Node, Ns};
use crate::Report;
use std::collections::HashMap;
use std::rc::Rc;
use typeset::font::{FaceId, Family};
use typeset::model::{
    Align, Block, Field, FieldKind, HFrom, Inline, LineSpacing, Link, NumberFormat, Offset,
    PageNumbering, PageSetup, Paragraph, ParagraphStyle, PerPage, Picture, Position, RunStyle,
    Section, SectionStart, TabAlign, TabStop, Table, VFrom,
};

/// The largest first page number Word accepts.
const MAX_PAGE_NUMBER: u32 = 32767;

/// What a part refers to by relationship id.
#[derive(Debug, Default)]
pub struct Rels {
    /// External hyperlink targets.
    pub hyperlinks: Vec<(String, String)>,
    /// Image part names; `None` for an image linked from outside the file.
    pub images: Vec<(String, Option<String>)>,
}

/// Parts the body refers to by relationship id.
#[derive(Debug, Default)]
pub struct Parts {
    /// Header and footer parts, by relationship id, with their own
    /// relationships.
    pub margins: Vec<(String, Element, Rels)>,
    /// The main part's relationships.
    pub rels: Rels,
    /// Even pages have their own headers and footers (`w:evenAndOddHeaders`).
    pub even_and_odd: bool,
    /// Tables placed as before Word 2013: cell text, not the left border,
    /// lines up with the indent.
    pub legacy_tables: bool,
    /// The footnotes and endnotes parts, with their own relationships.
    pub notes: [Option<(Element, Rels)>; 2],
    /// How footnotes and endnotes are numbered.
    pub note_numbering: [NoteNumbering; 2],
}

/// What the body holds, read into the model.
pub struct Body {
    pub sections: Vec<Section>,
    pub links: Vec<Link>,
    pub report: Report,
    /// Image parts used, by picture image index.
    pub images: Vec<String>,
    pub footnotes: Vec<Vec<Block>>,
    pub endnotes: Vec<Block>,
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
    /// Relationships of the part being read.
    rels: &'a Rels,
    next_hyperlink: usize,
    /// Image parts used, by picture image index.
    pub images: Vec<String>,
    /// Pictures text wraps around, each a paragraph of its own waiting to
    /// go above the paragraph that holds it.
    wrapped: Vec<Paragraph>,
    /// What the table style gives the cell being read.
    cell: CellStyle,
    /// Tables the walker is inside.
    depth: usize,
    footnotes: Vec<Vec<Block>>,
    endnotes: Vec<Block>,
    /// Footnotes and endnotes numbered so far, in the section.
    note_count: [u32; 2],
    /// The mark of the note being read.
    note_mark: Option<String>,
    /// Where the last footnote and endnote were found in their parts.
    next_note: [usize; 2],
    /// Reading a header, footer or note: notes referred to there aren't read.
    in_part: bool,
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
            rels: &parts.rels,
            next_hyperlink: 0,
            images: Vec::new(),
            wrapped: Vec::new(),
            footnotes: Vec::new(),
            endnotes: Vec::new(),
            note_count: [0; 2],
            note_mark: None,
            next_note: [0; 2],
            in_part: false,
            cell: Default::default(),
            depth: 0,
        }
    }

    /// Walk the body.
    pub fn body(mut self, body: &Element) -> Body {
        self.blocks_of(body);
        // The body's own sectPr describes the last section. A section break
        // in the last paragraph leaves it empty: nothing to lay out.
        if !(self.blocks.is_empty() && !self.sections.is_empty()) {
            let last = body.child(Ns::W, "sectPr");
            self.end_section(last);
        }
        Body {
            sections: self.sections,
            links: self.links,
            report: self.report,
            images: self.images,
            footnotes: self.footnotes,
            endnotes: self.endnotes,
        }
    }

    fn end_section(&mut self, sect: Option<&Element>) {
        let (mut section, title_page) = section_setup(sect, self.tab_stop);
        section.blocks = std::mem::take(&mut self.blocks);
        let page = section.page;
        limit_beside(&mut section.blocks, page.height - page.top - page.bottom);
        section.headers = self.margins(sect, "headerReference", title_page, true);
        section.footers = self.margins(sect, "footerReference", title_page, false);
        self.sections.push(section);
        for (count, numbering) in self.note_count.iter_mut().zip(self.parts.note_numbering) {
            if numbering.each_section {
                *count = 0;
            }
        }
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
        let Some((_, root, rels)) = parts.margins.iter().find(|(i, ..)| i == id) else {
            return Rc::default();
        };
        let blocks: Rc<[Block]> = self.part_blocks(root, rels).into();
        self.read_margins.push((id.to_string(), blocks.clone()));
        blocks
    }

    /// The blocks of `root`, in a part with relationships `rels`, read on
    /// their own: nothing open where the walker is carries over.
    fn part_blocks(&mut self, root: &Element, rels: &'a Rels) -> Vec<Block> {
        let outer = (
            std::mem::take(&mut self.blocks),
            std::mem::take(&mut self.anchors),
            std::mem::take(&mut self.fields),
            self.link.take(),
            std::mem::replace(&mut self.rels, rels),
            std::mem::take(&mut self.next_hyperlink),
            std::mem::take(&mut self.wrapped),
            std::mem::take(&mut self.cell),
            std::mem::replace(&mut self.in_part, true),
        );
        self.blocks_of(root);
        let blocks = std::mem::replace(&mut self.blocks, outer.0);
        (self.anchors, self.fields, self.link) = (outer.1, outer.2, outer.3);
        (self.rels, self.next_hyperlink) = (outer.4, outer.5);
        (self.wrapped, self.cell, self.in_part) = (outer.6, outer.7, outer.8);
        blocks
    }

    /// A footnote or endnote reference `e` in run `r` with `style`: the
    /// note is read here, numbered in order. A footnote's mark refers to it;
    /// an endnote's links to it at the end of the document. Notes referred
    /// to from headers, footers or other notes are left out and reported.
    fn note(&mut self, r: &Element, e: &Element, style: &RunStyle, out: &mut Vec<Inline>) {
        let endnote = e.name == "endnoteReference";
        let parts = self.parts;
        let ([foot, end], [foot_numbering, end_numbering]) = (&parts.notes, parts.note_numbering);
        let [foot_count, end_count] = &mut self.note_count;
        let [foot_next, end_next] = &mut self.next_note;
        let (part, numbering, count, next, tag) = if endnote {
            (end, end_numbering, end_count, end_next, "endnote")
        } else {
            (foot, foot_numbering, foot_count, foot_next, "footnote")
        };
        // Searched from after the last found: notes are stored in order.
        let found =
            part.as_ref()
                .filter(|_| !self.in_part)
                .and_then(|(root, rels)| {
                    let id = e.attr(Ns::W, "id")?;
                    let n = root.children.len();
                    let start = *next;
                    let note = (0..n).map(|k| (start + k) % n).find_map(|i| {
                        match root.children.get(i) {
                            Some(Node::Element(c))
                                if c.is(Ns::W, tag) && c.attr(Ns::W, "id") == Some(id) =>
                            {
                                *next = i + 1;
                                Some(c)
                            }
                            _ => None,
                        }
                    })?;
                    Some((note, rels))
                });
        let Some((note, rels)) = found else {
            self.report.footnotes += 1;
            return;
        };
        // A custom mark is the run text after the reference, already in the text.
        let custom = e
            .attr(Ns::W, "customMarkFollows")
            .is_some_and(|v| matches!(v, "1" | "true" | "on"));
        let (mark, shown) = if custom {
            let after = r.children_named(Ns::W, "t").map(Element::text).collect();
            (String::new(), after)
        } else {
            *count += 1;
            let mark = numbering.mark(*count);
            (mark.clone(), mark)
        };
        let outer = self.note_mark.replace(shown);
        let mut blocks = self.part_blocks(note, rels);
        self.note_mark = outer;
        if !endnote {
            out.push(Inline::Note(self.footnotes.len(), mark, style.clone()));
            self.footnotes.push(blocks);
            return;
        }
        let anchor = format!("_Endnote{}", self.endnotes.len());
        let mut style = style.clone();
        // The mark links to the note's first paragraph; one starting with a
        // table has nowhere to link to.
        if let Some(Block::Paragraph(first)) = blocks.first_mut() {
            first.anchors.push(anchor.clone());
            style.link = Some(self.link_index(Link::Anchor(anchor)));
        }
        if !mark.is_empty() {
            out.push(Inline::Text(mark, style));
        }
        self.endnotes.extend(blocks);
    }

    /// The external target of relationship `id` of the part being read,
    /// searched from after the last found: Word lists them in document order.
    fn hyperlink(&mut self, id: &str) -> Option<&'a str> {
        let list = &self.rels.hyperlinks;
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
                    let mut paragraph = self.paragraph(e);
                    let mut wrapped = std::mem::take(&mut self.wrapped);
                    // A page break before the paragraph comes before its pictures.
                    if let Some(first) = wrapped.first_mut() {
                        first.style.page_break_before = paragraph.style.page_break_before;
                        paragraph.style.page_break_before = false;
                    }
                    self.blocks
                        .extend(wrapped.into_iter().map(Block::Paragraph));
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
        let styles = self.styles;
        // As LibreOffice does, nested tables stay where their indent puts them.
        let legacy = self.parts.legacy_tables && self.depth == 0;
        table::read(tbl, styles, legacy, |tc, style| {
            let outer = (
                std::mem::take(&mut self.blocks),
                std::mem::replace(&mut self.cell, style),
            );
            self.depth += 1;
            self.blocks_of(tc);
            self.depth -= 1;
            self.cell = outer.1;
            std::mem::replace(&mut self.blocks, outer.0)
        })
    }

    fn paragraph(&mut self, p: &Element) -> Paragraph {
        let ppr = p.child(Ns::W, "pPr");
        let direct = ppr.map(ParaProps::parse).unwrap_or_default();
        let base = self.styles.paragraph(&direct, &self.cell.para);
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
                .paragraph_in_list(&direct, &level.para, &self.cell.para),
            None => base,
        };
        let mark_direct = ppr
            .and_then(|p| p.child(Ns::W, "rPr"))
            .map(RunProps::parse)
            .unwrap_or_default();
        let mark = self.styles.run(&direct, None, &mark_direct, &self.cell.run);
        let mut inlines = Vec::new();
        if let (Some((id, l)), Some(level)) = (&list, &level) {
            let mut props = self.styles.run(
                &direct,
                None,
                &mark_direct.overlay(&level.run),
                &self.cell.run,
            );
            let font = font_name(props.font.as_ref(), self.theme).to_string();
            let symbols = is_symbol_font(&font);
            if symbols {
                // Symbol-font characters are drawn as their Unicode
                // equivalents in the paragraph's font. Only the template's
                // own are symbol codes: a number's § (Chicago) is not.
                props.font = mark.font.clone();
            }
            let literal = |ch| if symbols { symbol_char(&font, ch) } else { ch };
            if let Some(label) = self.numbering.next(id, *l, literal) {
                if level.unsupported {
                    self.report.number_formats += 1;
                }
                let text = label.text;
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
                        let props = self.styles.run(para, None, &rpr, &self.cell.run);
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
        let props = self.styles.run(para, character, &direct, &self.cell.run);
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
                _ if hidden => {}
                "footnoteReference" | "endnoteReference" => self.note(r, e, &style, out),
                "footnoteRef" | "endnoteRef" => {
                    if let Some(mark) = self.note_mark.clone() {
                        out.push(Inline::Text(mark, style.clone()));
                    }
                }
                "drawing" | "pict" | "object" => self.drawn(drawing::read(e), &style, out),
                "AlternateContent" => self.alternate_drawn(e, &style, out),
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

    /// A drawing with a fallback (`mc:AlternateContent` in a run): the
    /// DrawingML picture when the choice holds one, else the fallback (VML).
    fn alternate_drawn(&mut self, e: &Element, style: &RunStyle, out: &mut Vec<Inline>) {
        let drawable = |c: &&Element| c.is(Ns::W, "drawing") || c.is(Ns::W, "pict");
        let choice = e
            .children_named(Ns::Mc, "Choice")
            .flat_map(Element::elements)
            .find(|c| c.is(Ns::W, "drawing"));
        let fallback: Vec<&Element> = e
            .child(Ns::Mc, "Fallback")
            .into_iter()
            .flat_map(Element::elements)
            .filter(drawable)
            .collect();
        let chosen = choice.map(drawing::read);
        match chosen {
            Some(picture) if fallback.is_empty() || picture.is_some() => {
                self.drawn(picture, style, out);
            }
            _ => {
                for f in fallback {
                    self.drawn(drawing::read(f), style, out);
                }
            }
        }
    }

    /// A picture in a run with `style`: into the line, or above the
    /// paragraph as a line of its own; anything else drawn is reported.
    /// `None` is something drawn that isn't a picture.
    fn drawn(&mut self, drawn: Option<Drawn>, style: &RunStyle, out: &mut Vec<Inline>) {
        let rels = self.rels;
        let found = drawn.and_then(|d| {
            rels.images
                .iter()
                .find(|(id, _)| id == d.image)
                .and_then(|(_, name)| name.as_ref())
                .map(|name| (d, name))
        });
        let Some((drawn, name)) = found else {
            self.report.pictures += 1;
            return;
        };
        let mut picture = drawn.picture;
        if picture.width <= 0.0 || picture.height <= 0.0 {
            return;
        }
        // Documents hold few distinct images: found by search.
        picture.image = match self.images.iter().position(|n| n == name) {
            Some(index) => index,
            None => {
                self.images.push(name.clone());
                self.images.len() - 1
            }
        };
        let mut style = style.clone();
        if let Some(uri) = drawn.link.and_then(|id| self.hyperlink(id)) {
            style.link = Some(self.link_index(Link::Uri(uri.to_string())));
        }
        let link = style.link;
        // In a header, footer, note or table cell, a picture text flows
        // beside gets a line of its own: text flows beside one only in the
        // body.
        let place = match drawn.place {
            Place::Float(p) if self.in_part || self.depth > 0 => match p.wrap {
                Some(w) => Place::Line {
                    x: p.x,
                    x_from: p.x_from,
                    space: (w.dist.top, w.dist.bottom),
                },
                None => drawn.place,
            },
            place => place,
        };
        match place {
            Place::Inline => out.push(Inline::Picture(picture, style)),
            Place::Float(position) => out.push(Inline::Float(picture, position, link)),
            Place::Line { x, x_from, space } => {
                let line = own_line(picture, (x, x_from), space, link, style);
                self.wrapped.push(line);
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
        let auto = match background.or(self.cell.fill) {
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

/// A character of a symbol font as Unicode. Symbol characters (the
/// private use area and the upper half of the code page) without an
/// equivalent become bullets; others, such as ASCII punctuation, stay.
fn symbol_char(font: &str, ch: char) -> char {
    match u32::from(ch) {
        0x80..=0xFF | 0xF000..=0xF0FF => symbol(Some(font), u32::from(ch)).unwrap_or('•'),
        _ => ch,
    }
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
/// A paragraph of one line exactly a picture's height, drawn at its top and
/// kept with the next: a picture's line of its own.
fn own_line(
    picture: Picture,
    (x, x_from): (Offset, HFrom),
    space: (f32, f32),
    link: Option<usize>,
    mark: RunStyle,
) -> Paragraph {
    let position = Position {
        x,
        x_from,
        y: Offset::At(0.0),
        y_from: VFrom::Line,
        behind: false,
        wrap: None,
    };
    Paragraph {
        style: ParagraphStyle {
            space_before: space.0,
            space_after: space.1,
            line: LineSpacing::Exact(picture.height),
            keep_next: true,
            ..ParagraphStyle::default()
        },
        inlines: vec![Inline::Float(picture, position, link)],
        mark,
        outline: None,
        anchors: Vec::new(),
    }
}

/// Give a line of its own to each picture text would flow beside that
/// reaches past the top half of the text area, `body` tall from its
/// paragraph's top: the picture and the lines beside it must fit on a page.
fn limit_beside(blocks: &mut Vec<Block>, body: f32) {
    let tall = |inline: &Inline| match inline {
        Inline::Float(picture, position, _) => position.wrap.is_some_and(|w| {
            let y = match position.y {
                Offset::At(d) => d,
                _ => 0.0,
            };
            y + picture.height + w.dist.bottom > body / 2.0
        }),
        _ => false,
    };
    let mut at = 0;
    while at < blocks.len() {
        let Some(Block::Paragraph(p)) = blocks.get_mut(at) else {
            at += 1;
            continue;
        };
        let (moved, kept): (Vec<Inline>, Vec<Inline>) =
            std::mem::take(&mut p.inlines).into_iter().partition(tall);
        p.inlines = kept;
        let mut lines = Vec::new();
        for inline in moved {
            if let Inline::Float(picture, position, link) = inline {
                let space = position
                    .wrap
                    .map_or((0.0, 0.0), |w| (w.dist.top, w.dist.bottom));
                let line = own_line(
                    picture,
                    (position.x, position.x_from),
                    space,
                    link,
                    p.mark.clone(),
                );
                lines.push(Block::Paragraph(line));
            }
        }
        // A page break before the paragraph comes before its pictures.
        if let Some(Block::Paragraph(first)) = lines.first_mut() {
            first.style.page_break_before = std::mem::take(&mut p.style.page_break_before);
        }
        let count = lines.len();
        blocks.splice(at..at, lines);
        at += count + 1;
    }
}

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
        format: numbers
            .and_then(|n| n.attr(Ns::W, "fmt"))
            .and_then(number_format)
            .unwrap_or(NumberFormat::Decimal),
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
