//! Walks `word/document.xml` and builds the typeset model, resolving every
//! paragraph's and run's formatting.

use crate::fonts::{family_for, font_name, FontTable, Theme};
use crate::numbering::{Numbering, Suffix};
use crate::styles::{twips, ParaProps, RunProps, Styles, TabKind};
use crate::xml::{Element, Ns};
use crate::Report;
use std::collections::HashMap;
use typeset::font::{FaceId, Family};
use typeset::model::{
    Align, Block, Field, FieldKind, Inline, LineSpacing, Link, Margins, NumberFormat,
    PageNumbering, PageSetup, Paragraph, ParagraphStyle, RunStyle, Section, SectionStart, TabAlign,
    TabStop,
};

/// Parts the body refers to by relationship id.
#[derive(Debug, Default)]
pub struct Parts {
    /// Header and footer parts, by relationship id.
    pub margins: Vec<(String, Element)>,
    /// External hyperlink targets, by relationship id.
    pub hyperlinks: Vec<(String, String)>,
    /// Even pages have their own headers and footers (`w:evenAndOddHeaders`).
    pub even_and_odd: bool,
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

/// Reads a field instruction such as `PAGE \* roman` or `HYPERLINK "url"`.
fn field_code(instr: &str) -> Option<Code> {
    let mut words = instr.split_whitespace();
    let name = words.next()?.to_ascii_uppercase();
    let kind = match name.as_str() {
        "PAGE" => FieldKind::Page,
        "NUMPAGES" => FieldKind::Pages,
        "SECTIONPAGES" => FieldKind::SectionPages,
        "HYPERLINK" => {
            let mut target = None;
            let mut anchor = None;
            let mut rest = words.map(|w| w.trim_matches('"'));
            while let Some(word) = rest.next() {
                match word {
                    "\\l" => anchor = rest.next(),
                    w if w.starts_with('\\') => {}
                    w if target.is_none() && !w.is_empty() => target = Some(w),
                    _ => {}
                }
            }
            return match (target, anchor) {
                (Some(url), _) => Some(Code::Link(Link::Uri(url.to_string()))),
                (None, Some(name)) => Some(Code::Link(Link::Anchor(name.to_string()))),
                _ => None,
            };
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
    headers: [Option<Vec<Block>>; 3],
    footers: [Option<Vec<Block>>; 3],
    /// Headers and footers read so far, by relationship id.
    read_margins: Vec<(String, Vec<Block>)>,
    /// Reading a header or footer: its relationships aren't loaded.
    in_margin: bool,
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
            in_margin: false,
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
        let blocks = std::mem::take(&mut self.blocks);
        let (page, start, numbering, title_page) = page_setup(sect, self.tab_stop);
        let headers = self.margins(sect, "headerReference", title_page, true);
        let footers = self.margins(sect, "footerReference", title_page, false);
        self.sections.push(Section {
            page,
            start,
            blocks,
            headers,
            footers,
            numbering,
        });
    }

    /// A section's headers or footers: its own references, else those in effect.
    fn margins(
        &mut self,
        sect: Option<&Element>,
        reference: &str,
        title_page: bool,
        headers: bool,
    ) -> Margins {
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
        Margins {
            default: default.clone().unwrap_or_default(),
            first: title_page.then(|| first.clone().unwrap_or_default()),
            even: self
                .parts
                .even_and_odd
                .then(|| even.clone().unwrap_or_default()),
        }
    }

    /// The blocks of the header or footer part with relationship `id`.
    fn margin(&mut self, id: &str) -> Vec<Block> {
        if let Some((_, blocks)) = self.read_margins.iter().find(|(i, _)| i == id) {
            return blocks.clone();
        }
        let Some((_, root)) = self.parts.margins.iter().find(|(i, _)| i == id) else {
            return Vec::new();
        };
        let body = std::mem::take(&mut self.blocks);
        let anchors = std::mem::take(&mut self.anchors);
        self.in_margin = true;
        self.blocks_of(root);
        self.in_margin = false;
        self.anchors = anchors;
        let blocks = std::mem::replace(&mut self.blocks, body);
        self.read_margins.push((id.to_string(), blocks.clone()));
        blocks
    }

    /// The index of `link` in the document's links, added if new.
    fn link_index(&mut self, link: Link) -> usize {
        match self.links.iter().position(|l| *l == link) {
            Some(i) => i,
            None => {
                self.links.push(link);
                self.links.len() - 1
            }
        }
    }

    fn blocks_of(&mut self, parent: &Element) {
        for e in parent.elements() {
            match (e.ns, e.name.as_str()) {
                (Ns::W, "p") => {
                    let paragraph = self.paragraph(e);
                    self.blocks.push(Block::Paragraph(paragraph));
                    if let Some(sect) = e.child(Ns::W, "pPr").and_then(|p| p.child(Ns::W, "sectPr"))
                    {
                        self.end_section(Some(sect));
                    }
                }
                (Ns::W, "tbl") => {
                    // Until tables are laid out as grids, their cells read in order.
                    self.report.tables += 1;
                    self.cells(e);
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

    /// The cells of a table or row, through the content controls and custom
    /// XML that may wrap rows and cells (§17.5).
    fn cells(&mut self, parent: &Element) {
        for e in parent.elements() {
            match (e.ns, e.name.as_str()) {
                (Ns::W, "tr" | "customXml") => self.cells(e),
                (Ns::W, "sdt") => {
                    if let Some(content) = e.child(Ns::W, "sdtContent") {
                        self.cells(content);
                    }
                }
                (Ns::W, "tc") => self.blocks_of(e),
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, p: &Element) -> Paragraph {
        let ppr = p.child(Ns::W, "pPr");
        let direct = ppr.map(ParaProps::parse).unwrap_or_default();
        let base = self.styles.paragraph(&direct);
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
            Some(level) => self.styles.paragraph_in_list(&direct, &level.para),
            None => base,
        };
        let mark_direct = ppr
            .and_then(|p| p.child(Ns::W, "rPr"))
            .map(RunProps::parse)
            .unwrap_or_default();
        let mark = self.styles.run(&direct, None, &mark_direct);
        let mut inlines = Vec::new();
        if let (Some((id, l)), Some(level)) = (&list, &level) {
            if let Some(label) = self.numbering.next(id, *l) {
                if level.unsupported {
                    self.report.number_formats += 1;
                }
                let mut props = self
                    .styles
                    .run(&direct, None, &mark_direct.overlay(&level.run));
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
            outline: resolved.outline.filter(|l| *l < 9 && !self.in_margin),
            anchors: std::mem::take(&mut self.anchors),
        }
    }

    fn inlines(&mut self, parent: &Element, para: &ParaProps, out: &mut Vec<Inline>) {
        for e in parent.elements() {
            match (e.ns, e.name.as_str()) {
                (Ns::W, "r") => self.run(e, para, out),
                (Ns::W, "hyperlink") => {
                    let target = match e.attr(Ns::R, "id") {
                        // A header's relationships aren't loaded: its ids aren't the body's.
                        Some(id) if !self.in_margin => {
                            let target = self.parts.hyperlinks.iter().find(|(i, _)| i == id);
                            target.map(|(_, uri)| Link::Uri(uri.clone()))
                        }
                        _ => e.attr(Ns::W, "anchor").map(|a| Link::Anchor(a.to_string())),
                    };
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
                        let props = self.styles.run(para, None, &rpr);
                        if props.vanish != Some(true) {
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
        let props = self.styles.run(para, character, &direct);
        let hidden = props.vanish == Some(true);
        let style = self.run_style(&props);
        for e in r.elements().filter(|e| e.ns == Ns::W || e.ns == Ns::Mc) {
            if e.is(Ns::W, "fldChar") {
                self.field_char(e, Some((&props, &style, &mut *out)));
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
                if !field.showing {
                    field.showing = true;
                    match field_code(&field.instr) {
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
        RunStyle {
            face: FaceId {
                family: self.family(&name),
                bold: props.bold == Some(true),
                italic: props.italic == Some(true),
            },
            size: props.size.unwrap_or(10.0).clamp(1.0, 1638.0),
            color: props.color.unwrap_or([0, 0, 0]),
            underline: props.underline == Some(true),
            strike: props.strike == Some(true),
            baseline: props.baseline.unwrap_or(typeset::model::Baseline::Normal),
            background: props.highlight.flatten().or(props.shading.flatten()),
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

/// Page size, margins and how the section starts, from a `w:sectPr`.
/// Page size, margins, how the section starts and numbers its pages, and
/// whether its first page has its own header and footer, from a `w:sectPr`.
fn page_setup(
    sect: Option<&Element>,
    tab_stop: f32,
) -> (PageSetup, SectionStart, PageNumbering, bool) {
    let mut page = PageSetup {
        tab_stop,
        ..PageSetup::default()
    };
    let Some(sect) = sect else {
        return (page, SectionStart::NewPage, PageNumbering::default(), false);
    };
    let attr =
        |e: Option<&Element>, name: &str| e.and_then(|e| e.attr(Ns::W, name)).and_then(twips);
    let size = sect.child(Ns::W, "pgSz");
    page.width = attr(size, "w").filter(|w| *w >= 72.0).unwrap_or(page.width);
    page.height = attr(size, "h")
        .filter(|h| *h >= 72.0)
        .unwrap_or(page.height);
    let margins = sect.child(Ns::W, "pgMar");
    page.top = attr(margins, "top").map_or(page.top, f32::abs);
    page.bottom = attr(margins, "bottom").map_or(page.bottom, f32::abs);
    page.left = attr(margins, "left")
        .or(attr(margins, "start"))
        .unwrap_or(page.left)
        + attr(margins, "gutter").unwrap_or(0.0);
    page.right = attr(margins, "right")
        .or(attr(margins, "end"))
        .unwrap_or(page.right);
    page.header = attr(margins, "header").map_or(page.header, |h| h.clamp(0.0, page.height / 3.0));
    page.footer = attr(margins, "footer").map_or(page.footer, |f| f.clamp(0.0, page.height / 3.0));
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
            .and_then(|v| v.trim().parse::<u32>().ok()),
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
    (page, start, numbering, title_page)
}
