//! Writes paragraphs and tables as a WordprocessingML package (ECMA-376
//! Part 1): the document, its styles, list numbering and settings, and the
//! relationships and content types that tie them together. Zipping is left
//! to the caller.

use crate::font::Font;
use crate::reflow::{
    Align, Block, Border, Cell, Flow, Format, List, Numbering, Paragraph, Punct, Run, Setup, Table,
};
use std::fmt::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Points to twentieths of a point, as most measures are written.
fn twips(points: f32) -> i32 {
    (points * 20.0).round() as i32
}

/// `text` with XML's special characters escaped and characters XML
/// can't hold left out.
fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
}

/// The document's defaults: the font, size and line pitch of its body text.
pub struct Defaults {
    pub font: u16,
    pub size: f32,
    pub line: f32,
}

/// The defaults: the style with the most characters, and the most common
/// pitch of paragraphs in it.
pub fn defaults(paragraphs: &[&Paragraph]) -> Defaults {
    let mut counts: Vec<((u16, f32), usize)> = Vec::new();
    let mut lines: Vec<(i32, usize)> = Vec::new();
    for p in paragraphs {
        for run in &p.runs {
            let n = run.text.len();
            match counts.iter_mut().find(|c| c.0 == (run.font, run.size)) {
                Some(c) => c.1 += n,
                None => counts.push(((run.font, run.size), n)),
            }
        }
        if p.line > 0.0 {
            let key = twips(p.line);
            match lines.iter_mut().find(|l| l.0 == key) {
                Some(l) => l.1 += 1,
                None => lines.push((key, 1)),
            }
        }
    }
    let (font, size) = counts.iter().max_by_key(|c| c.1).map_or((0, 11.0), |c| c.0);
    let line = lines
        .iter()
        .max_by_key(|l| l.1)
        .map_or(0.0, |l| l.0 as f32 / 20.0);
    Defaults { font, size, line }
}

fn section(out: &mut String, setup: &Setup) {
    let _ = write!(
        out,
        r#"<w:sectPr><w:pgSz w:w="{}" w:h="{}"{}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="0"/></w:sectPr>"#,
        twips(setup.width),
        twips(setup.height),
        if setup.width > setup.height {
            r#" w:orient="landscape""#
        } else {
            ""
        },
        twips(setup.top),
        twips(setup.right),
        twips(setup.bottom),
        twips(setup.left),
        twips(setup.top / 2.0),
        twips(setup.bottom / 2.0),
    );
}

fn run(out: &mut String, run: &Run, fonts: &[Font], defaults: &Defaults) {
    out.push_str("<w:r>");
    let mut props = String::new();
    let family = |i: u16| fonts.get(usize::from(i)).map(|f| f.family.as_str());
    if family(run.font) != family(defaults.font) {
        if let Some(font) = fonts.get(usize::from(run.font)) {
            props.push_str(r#"<w:rFonts w:ascii=""#);
            escape(&mut props, &font.family);
            props.push_str(r#"" w:hAnsi=""#);
            escape(&mut props, &font.family);
            props.push_str(r#"" w:cs=""#);
            escape(&mut props, &font.family);
            props.push_str(r#"" w:eastAsia=""#);
            escape(&mut props, &font.family);
            props.push_str(r#""/>"#);
        }
    }
    if run.bold {
        props.push_str("<w:b/><w:bCs/>");
    }
    if run.italic {
        props.push_str("<w:i/><w:iCs/>");
    }
    if run.color != [0, 0, 0] {
        let [r, g, b] = run.color;
        let _ = write!(props, r#"<w:color w:val="{r:02X}{g:02X}{b:02X}"/>"#);
    }
    if run.size != defaults.size {
        let half = (run.size * 2.0).round() as i32;
        let _ = write!(props, r#"<w:sz w:val="{half}"/><w:szCs w:val="{half}"/>"#);
    }
    if !props.is_empty() {
        let _ = write!(out, "<w:rPr>{props}</w:rPr>");
    }
    for (i, text) in run.text.split('\t').enumerate() {
        if i > 0 {
            out.push_str("<w:tab/>");
        }
        if !text.is_empty() {
            out.push_str(r#"<w:t xml:space="preserve">"#);
            escape(out, text);
            out.push_str("</w:t>");
        }
    }
    out.push_str("</w:r>");
}

fn paragraph(
    out: &mut String,
    p: &Paragraph,
    fonts: &[Font],
    defaults: &Defaults,
    end: Option<&Setup>,
) {
    out.push_str("<w:p><w:pPr>");
    if let Some(level) = p.heading {
        let _ = write!(out, r#"<w:pStyle w:val="Heading{level}"/>"#);
    }
    if p.page_break {
        out.push_str("<w:pageBreakBefore/>");
    }
    if let Some((num, level)) = p.list {
        let _ = write!(
            out,
            r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr>"#
        );
    }
    if let Some(tab) = p.tab {
        let _ = write!(
            out,
            r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="{}"/></w:tabs>"#,
            twips(tab)
        );
    }
    let before = twips(p.before);
    let line = twips(p.line);
    if before > 0 || (line > 0 && line != twips(defaults.line)) {
        out.push_str("<w:spacing");
        if before > 0 {
            let _ = write!(out, r#" w:before="{before}""#);
        }
        if line > 0 && line != twips(defaults.line) {
            let _ = write!(out, r#" w:line="{line}" w:lineRule="atLeast""#);
        }
        out.push_str("/>");
    }
    let (indent, first) = (twips(p.indent), twips(p.first_line));
    // A list item's indents are its own, over its level's.
    if indent != 0 || first != 0 || p.list.is_some() {
        let _ = write!(out, r#"<w:ind w:left="{indent}""#);
        match first {
            0 => {}
            f if f > 0 => {
                let _ = write!(out, r#" w:firstLine="{f}""#);
            }
            f => {
                let _ = write!(out, r#" w:hanging="{}""#, -f);
            }
        }
        out.push_str("/>");
    }
    let jc = match p.align {
        Align::Left => None,
        Align::Center => Some("center"),
        Align::Right => Some("right"),
        Align::Justify => Some("both"),
    };
    if let Some(jc) = jc {
        let _ = write!(out, r#"<w:jc w:val="{jc}"/>"#);
    }
    // A section ending here: the page size changes after this paragraph.
    if let Some(setup) = end {
        section(out, setup);
    }
    out.push_str("</w:pPr>");
    for r in &p.runs {
        run(out, r, fonts, defaults);
    }
    out.push_str("</w:p>");
}

fn same_size(a: &Setup, b: &Setup) -> bool {
    (a.width - b.width).abs() < 1.0 && (a.height - b.height).abs() < 1.0
}

/// An empty paragraph between blocks: a page break or space before a
/// table, a section end after one, or a break between two tables, which
/// Word would otherwise join. It takes `height` points, at least one.
fn spacer(out: &mut String, page_break: bool, height: f32, end: Option<&Setup>) {
    out.push_str("<w:p><w:pPr>");
    if page_break {
        out.push_str("<w:pageBreakBefore/>");
    }
    let _ = write!(
        out,
        r#"<w:spacing w:line="{}" w:lineRule="exact"/>"#,
        twips(height.max(1.0))
    );
    // Run properties come before a section's in a paragraph's.
    out.push_str(r#"<w:rPr><w:sz w:val="2"/></w:rPr>"#);
    if let Some(setup) = end {
        section(out, setup);
    }
    out.push_str("</w:pPr></w:p>");
}

fn border(out: &mut String, side: &str, border: Option<Border>) {
    match border {
        Some(b) => {
            let [r, g, bl] = b.color;
            let _ = write!(
                out,
                r#"<w:{side} w:val="{}" w:sz="{}" w:space="0" w:color="{r:02X}{g:02X}{bl:02X}"/>"#,
                if b.dashed { "dashed" } else { "single" },
                ((b.width * 8.0).round() as i32).clamp(2, 96)
            );
        }
        None => {
            let _ = write!(out, r#"<w:{side} w:val="nil"/>"#);
        }
    }
}

fn cell(out: &mut String, t: &Table, c: &Cell, row: usize, fonts: &[Font], defaults: &Defaults) {
    let width: f32 = t
        .columns
        .iter()
        .skip(c.grid.c0)
        .take(c.grid.c1 - c.grid.c0)
        .sum();
    let _ = write!(
        out,
        r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/>"#,
        twips(width)
    );
    if c.grid.c1 - c.grid.c0 > 1 {
        let _ = write!(out, r#"<w:gridSpan w:val="{}"/>"#, c.grid.c1 - c.grid.c0);
    }
    if c.grid.r1 - c.grid.r0 > 1 {
        out.push_str(if row == c.grid.r0 {
            r#"<w:vMerge w:val="restart"/>"#
        } else {
            "<w:vMerge/>"
        });
    }
    out.push_str("<w:tcBorders>");
    let [top, right, bottom, left] = c.grid.borders;
    border(out, "top", top);
    border(out, "left", left);
    border(out, "bottom", bottom);
    border(out, "right", right);
    out.push_str("</w:tcBorders>");
    if let Some([r, g, b]) = c.grid.fill {
        let _ = write!(
            out,
            r#"<w:shd w:val="clear" w:color="auto" w:fill="{r:02X}{g:02X}{b:02X}"/>"#
        );
    }
    out.push_str("</w:tcPr>");
    if row == c.grid.r0 && !c.paragraphs.is_empty() {
        for p in &c.paragraphs {
            paragraph(out, p, fonts, defaults, None);
        }
    } else {
        out.push_str("<w:p/>");
    }
    out.push_str("</w:tc>");
}

fn table(out: &mut String, t: &Table, fonts: &[Font], defaults: &Defaults) {
    let width: f32 = t.columns.iter().sum();
    let margin = twips(t.margin);
    let _ = write!(
        out,
        r#"<w:tbl><w:tblPr><w:tblW w:w="{}" w:type="dxa"/><w:tblInd w:w="{}" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="{margin}" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="{margin}" w:type="dxa"/></w:tblCellMar><w:tblLook w:val="0000"/></w:tblPr><w:tblGrid>"#,
        twips(width),
        twips(t.indent),
    );
    for w in &t.columns {
        let _ = write!(out, r#"<w:gridCol w:w="{}"/>"#, twips(*w));
    }
    out.push_str("</w:tblGrid>");
    // The cells in each row, left to right: a merged cell in each it covers.
    let mut by_row: Vec<Vec<&Cell>> = vec![Vec::new(); t.rows.len()];
    for c in &t.cells {
        for row in by_row.iter_mut().take(c.grid.r1).skip(c.grid.r0) {
            row.push(c);
        }
    }
    for row in &mut by_row {
        row.sort_by_key(|c| c.grid.c0);
    }
    for ((row, height), cells) in t.rows.iter().enumerate().zip(by_row) {
        out.push_str("<w:tr><w:trPr>");
        if row == 0 && t.header {
            out.push_str("<w:tblHeader/>");
        }
        let _ = write!(
            out,
            r#"<w:trHeight w:val="{}" w:hRule="atLeast"/></w:trPr>"#,
            twips(*height)
        );
        for c in cells {
            cell(out, t, c, row, fonts, defaults);
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
}

/// `word/document.xml`: the blocks, in a section per run of pages of one
/// size.
pub fn document(flow: &Flow, fonts: &[Font], defaults: &Defaults) -> String {
    let (blocks, setups) = (&flow.blocks, &flow.setups);
    let mut out = String::with_capacity(blocks.len() * 400 + 1024);
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>"#
    );
    let page = |b: &Block| match b {
        Block::Paragraph(p) => p.page,
        Block::Table(t) => t.page,
    };
    for (i, block) in blocks.iter().enumerate() {
        let setup = setups.get(page(block));
        let next = blocks.get(i + 1);
        let end = match (setup, next.and_then(|n| setups.get(page(n)))) {
            (Some(a), Some(b)) if !same_size(a, b) => Some(a),
            _ => None,
        };
        match block {
            Block::Paragraph(p) => paragraph(&mut out, p, fonts, defaults, end),
            Block::Table(t) => {
                let after_table = i > 0 && matches!(blocks.get(i - 1), Some(Block::Table(_)));
                if t.page_break || t.before >= 2.0 || after_table {
                    spacer(&mut out, t.page_break, t.before, None);
                }
                table(&mut out, t, fonts, defaults);
                if end.is_some() {
                    spacer(&mut out, false, 1.0, end);
                }
            }
        }
    }
    if blocks.is_empty() {
        out.push_str("<w:p/>");
    }
    let last = blocks
        .last()
        .and_then(|b| setups.get(page(b)))
        .or(setups.first())
        .copied()
        .unwrap_or(Setup {
            width: 612.0,
            height: 792.0,
            top: 72.0,
            right: 72.0,
            bottom: 72.0,
            left: 72.0,
        });
    section(&mut out, &last);
    out.push_str("</w:body></w:document>");
    out
}

/// `word/numbering.xml`: a definition and an instance per list.
pub fn numbering(lists: &[List]) -> String {
    let mut out = String::with_capacity(lists.len() * 600 + 256);
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}">"#
    );
    for (i, list) in lists.iter().enumerate() {
        let _ = write!(out, r#"<w:abstractNum w:abstractNumId="{i}">"#);
        for (level, def) in list.iter().enumerate() {
            let (format, start) =
                def.unwrap_or((Format::Number(Numbering::Decimal, Punct::Dot), 1));
            let (kind, text) = match format {
                Format::Bullet(c) => ("bullet", c.to_string()),
                Format::Number(n, punct) => {
                    let kind = match n {
                        Numbering::Decimal => "decimal",
                        Numbering::LowerLetter => "lowerLetter",
                        Numbering::UpperLetter => "upperLetter",
                        Numbering::LowerRoman => "lowerRoman",
                        Numbering::UpperRoman => "upperRoman",
                    };
                    let n = level + 1;
                    let text = match punct {
                        Punct::Dot => format!("%{n}."),
                        Punct::Paren => format!("%{n})"),
                        Punct::Parens => format!("(%{n})"),
                    };
                    (kind, text)
                }
            };
            let _ = write!(
                out,
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="{start}"/><w:numFmt w:val="{kind}"/><w:lvlText w:val=""#
            );
            escape(&mut out, &text);
            out.push_str(r#""/><w:lvlJc w:val="left"/></w:lvl>"#);
        }
        out.push_str("</w:abstractNum>");
    }
    for i in 0..lists.len() {
        let _ = write!(
            out,
            r#"<w:num w:numId="{}"><w:abstractNumId w:val="{i}"/></w:num>"#,
            i + 1
        );
    }
    out.push_str("</w:numbering>");
    out
}

/// `word/styles.xml`: the defaults and heading styles that put headings in
/// Word's navigation pane.
pub fn styles(fonts: &[Font], defaults: &Defaults) -> String {
    let mut out = String::with_capacity(4096);
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr>"#
    );
    if let Some(font) = fonts.get(usize::from(defaults.font)) {
        out.push_str(r#"<w:rFonts w:ascii=""#);
        escape(&mut out, &font.family);
        out.push_str(r#"" w:hAnsi=""#);
        escape(&mut out, &font.family);
        out.push_str(r#"" w:cs=""#);
        escape(&mut out, &font.family);
        out.push_str(r#"" w:eastAsia=""#);
        escape(&mut out, &font.family);
        out.push_str(r#""/>"#);
    }
    let half = (defaults.size * 2.0).round() as i32;
    let _ = write!(
        out,
        r#"<w:sz w:val="{half}"/><w:szCs w:val="{half}"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:before="0" w:after="0""#
    );
    if defaults.line > 0.0 {
        let _ = write!(
            out,
            r#" w:line="{}" w:lineRule="atLeast""#,
            twips(defaults.line)
        );
    }
    out.push_str(r#"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#);
    for level in 1..=6 {
        let _ = write!(
            out,
            r#"<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:outlineLvl w:val="{}"/></w:pPr></w:style>"#,
            level - 1
        );
    }
    out.push_str("</w:styles>");
    out
}

pub const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/></Types>"#;

pub const PACKAGE_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

pub const DOCUMENT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#;

/// Word 2013 layout, so that a table's indent is to its border.
pub const SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#;
