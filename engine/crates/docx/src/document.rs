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
    Align, Block, Inline, LineSpacing, PageSetup, Paragraph, ParagraphStyle, RunStyle, Section,
    TabAlign, TabStop,
};

/// Word's small capitals: lowercase letters as capitals at this size.
const SMALL_CAPS: f32 = 0.8;

pub struct Walker<'a> {
    pub styles: &'a Styles,
    pub theme: &'a Theme,
    pub fonts: &'a FontTable,
    pub tab_stop: f32,
    pub numbering: Numbering,
    pub report: Report,
    /// Open complex fields: whether each shows its result yet (past `separate`).
    fields: Vec<bool>,
    sections: Vec<Section>,
    blocks: Vec<Block>,
    families: HashMap<String, Family>,
}

impl<'a> Walker<'a> {
    pub fn new(
        styles: &'a Styles,
        theme: &'a Theme,
        fonts: &'a FontTable,
        numbering: Numbering,
        tab_stop: f32,
    ) -> Self {
        Walker {
            styles,
            theme,
            fonts,
            tab_stop,
            numbering,
            report: Report::default(),
            fields: Vec::new(),
            sections: Vec::new(),
            blocks: Vec::new(),
            families: HashMap::new(),
        }
    }

    /// Walk the body; returns the sections.
    pub fn body(mut self, body: &Element) -> (Vec<Section>, Report) {
        self.blocks_of(body);
        // The body's own sectPr describes the last section. A section break
        // in the last paragraph leaves it empty: nothing to lay out.
        if self.blocks.is_empty() && !self.sections.is_empty() {
            return (self.sections, self.report);
        }
        let last = body.child(Ns::W, "sectPr");
        self.end_section(last);
        (self.sections, self.report)
    }

    fn end_section(&mut self, sect: Option<&Element>) {
        if let Some(sect) = sect {
            let references = sect
                .elements()
                .filter(|e| e.is(Ns::W, "headerReference") || e.is(Ns::W, "footerReference"))
                .count();
            self.report.headers_footers += references;
        }
        let (page, new_page) = page_setup(sect, self.tab_stop);
        let blocks = std::mem::take(&mut self.blocks);
        self.sections.push(Section {
            page,
            new_page,
            blocks,
        });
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
                _ => {}
            }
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
        }
    }

    fn inlines(&mut self, parent: &Element, para: &ParaProps, out: &mut Vec<Inline>) {
        for e in parent.elements() {
            match (e.ns, e.name.as_str()) {
                (Ns::W, "r") => self.run(e, para, out),
                (
                    Ns::W,
                    "hyperlink" | "ins" | "moveTo" | "smartTag" | "customXml" | "fldSimple" | "dir"
                    | "bdo",
                ) => self.inlines(e, para, out),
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
                self.field_char(e);
                continue;
            }
            if self.fields.iter().any(|showing| !showing) {
                continue; // field instructions, not its result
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

    /// A complex field's begin, separate or end mark.
    fn field_char(&mut self, e: &Element) {
        match e.attr(Ns::W, "fldCharType") {
            Some("begin") => self.fields.push(false),
            Some("separate") => {
                if let Some(top) = self.fields.last_mut() {
                    *top = true;
                }
            }
            Some("end") => {
                self.fields.pop();
            }
            _ => {}
        }
    }

    /// Deleted content shows nothing, but a field can start before it and
    /// end inside it: its marks still count.
    fn deleted(&mut self, parent: &Element) {
        for e in parent.elements() {
            if e.is(Ns::W, "fldChar") {
                self.field_char(e);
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
fn page_setup(sect: Option<&Element>, tab_stop: f32) -> (PageSetup, bool) {
    let mut page = PageSetup {
        tab_stop,
        ..PageSetup::default()
    };
    let Some(sect) = sect else {
        return (page, true);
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
    let new_page = sect.child(Ns::W, "type").and_then(Element::val) != Some("continuous");
    (page, new_page)
}
