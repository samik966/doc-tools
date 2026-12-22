//! Writes paragraphs as a WordprocessingML package (ECMA-376 Part 1):
//! the document, its styles, and the relationships and content types
//! that tie them together. Zipping is left to the caller.

use crate::font::Font;
use crate::reflow::{Align, Paragraph, Run, Setup};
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
pub fn defaults(paragraphs: &[Paragraph]) -> Defaults {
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
    out.push_str(r#"<w:t xml:space="preserve">"#);
    escape(out, &run.text);
    out.push_str("</w:t></w:r>");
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
    if indent != 0 || first != 0 {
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

/// `word/document.xml`: the paragraphs, in a section per run of pages of
/// one size.
pub fn document(
    paragraphs: &[Paragraph],
    setups: &[Setup],
    fonts: &[Font],
    defaults: &Defaults,
) -> String {
    let mut out = String::with_capacity(paragraphs.len() * 400 + 1024);
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>"#
    );
    for (i, p) in paragraphs.iter().enumerate() {
        let setup = setups.get(p.page);
        let next = paragraphs.get(i + 1).and_then(|n| setups.get(n.page));
        let end = match (setup, next) {
            (Some(a), Some(b)) if !same_size(a, b) => Some(a),
            _ => None,
        };
        paragraph(&mut out, p, fonts, defaults, end);
    }
    if paragraphs.is_empty() {
        out.push_str("<w:p/>");
    }
    let last = paragraphs
        .last()
        .and_then(|p| setups.get(p.page))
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

pub const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;

pub const PACKAGE_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

pub const DOCUMENT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
