//! Writes paragraphs and tables as a WordprocessingML package (ECMA-376
//! Part 1): the document, its header and footer, styles, list numbering
//! and settings, pictures and links, and the relationships and content
//! types that tie them together. Zipping is left to the caller.

use crate::font::Font;
use crate::image::Media;
use crate::reflow::{
    Align, Block, Border, Cell, Field, Figure, Flow, Format, List, Margin, MarginLine, Margins,
    Numbering, Paragraph, Piece, Punct, Run, Setup, Table,
};
use std::fmt::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";

/// What a package's parts share: the pictures written, by their index in
/// the document's pictures, in the order the media parts are named, and
/// the last drawing's id.
#[derive(Default)]
struct Package {
    media: Vec<usize>,
    drawings: u32,
}

/// A part's relationship to a picture (by its place in `Package::media`)
/// or a link (from 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rel {
    Image(usize),
    Link(u32),
}

impl Rel {
    fn id(self) -> String {
        match self {
            Rel::Image(m) => format!("rIdImage{}", m + 1),
            Rel::Link(l) => format!("rIdLink{l}"),
        }
    }
}

/// A part being written: its XML and relationships, and what parts share.
struct Writer<'a> {
    out: String,
    fonts: &'a [Font],
    defaults: &'a Defaults,
    package: &'a mut Package,
    rels: Vec<Rel>,
    /// What the first section's properties add: the header and footer
    /// references, then the page numbering and title page.
    first: Option<(String, String)>,
    /// Header and footer distances from the page's edges.
    distances: Option<(f32, f32)>,
}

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
fn defaults(paragraphs: &[&Paragraph]) -> Defaults {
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

impl Writer<'_> {
    fn section(&mut self, setup: &Setup) {
        let (refs, after) = self.first.take().unwrap_or_default();
        let (header, footer) = self
            .distances
            .unwrap_or((setup.top / 2.0, setup.bottom / 2.0));
        let out = &mut self.out;
        let _ = write!(
            out,
            r#"<w:sectPr>{refs}<w:pgSz w:w="{}" w:h="{}"{}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="0"/>{after}</w:sectPr>"#,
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
            twips(header),
            twips(footer),
        );
    }

    fn run(&mut self, run: &Run) {
        let (fonts, defaults, out) = (self.fonts, self.defaults, &mut self.out);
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

    /// The relationship's id, added to the part's.
    fn rel(&mut self, rel: Rel) -> String {
        if !self.rels.contains(&rel) {
            self.rels.push(rel);
        }
        rel.id()
    }

    /// A picture inline in the text (DrawingML, ECMA-376 Part 1, 20.4).
    fn drawing(&mut self, f: &Figure) {
        let slot = match self.package.media.iter().position(|&m| m == f.image) {
            Some(slot) => slot,
            None => {
                self.package.media.push(f.image);
                self.package.media.len() - 1
            }
        };
        let id = self.rel(Rel::Image(slot));
        self.package.drawings += 1;
        let n = self.package.drawings;
        let emu = |v: f32| ((v * 12_700.0).round() as i64).max(1);
        let (cx, cy) = (emu(f.width), emu(f.height));
        // The share cut off each side, in thousandths of a percent; under
        // half a percent is a clip drawn just inside the picture's edge.
        let mut crop = String::new();
        for (side, v) in ["l", "t", "r", "b"].iter().zip(f.view.crop) {
            let v = (v.clamp(0.0, 1.0) * 100_000.0).round() as u32;
            if v >= 500 {
                let _ = write!(crop, r#" {side}="{v}""#);
            }
        }
        if !crop.is_empty() {
            crop = format!("<a:srcRect{crop}/>");
        }
        let flip = match f.view.flip {
            (true, true) => r#" flipH="1" flipV="1""#,
            (true, false) => r#" flipH="1""#,
            (false, true) => r#" flipV="1""#,
            (false, false) => "",
        };
        let _ = write!(
            self.out,
            r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{n}" name="Picture {n}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="{n}" name="Picture {n}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{id}"/>{crop}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm{flip}><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        );
    }

    /// Runs, those in a link inside its hyperlink.
    fn runs(&mut self, runs: &[Run]) {
        let mut open = 0;
        for r in runs {
            if r.link != open {
                if open != 0 {
                    self.out.push_str("</w:hyperlink>");
                }
                if r.link != 0 {
                    let id = self.rel(Rel::Link(r.link));
                    let _ = write!(self.out, r#"<w:hyperlink r:id="{id}" w:history="1">"#);
                }
                open = r.link;
            }
            self.run(r);
        }
        if open != 0 {
            self.out.push_str("</w:hyperlink>");
        }
    }

    fn paragraph(&mut self, p: &Paragraph, end: Option<&Setup>) {
        let defaults = self.defaults;
        let out = &mut self.out;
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
            self.section(setup);
        }
        self.out.push_str("</w:pPr>");
        for f in &p.figures {
            self.drawing(f);
        }
        self.runs(&p.runs);
        self.out.push_str("</w:p>");
    }

    fn same_size(a: &Setup, b: &Setup) -> bool {
        (a.width - b.width).abs() < 1.0 && (a.height - b.height).abs() < 1.0
    }

    /// An empty paragraph between blocks: a page break or space before a
    /// table, a section end after one, or a break between two tables, which
    /// Word would otherwise join. It takes `height` points, at least one.
    fn spacer(&mut self, page_break: bool, height: f32, end: Option<&Setup>) {
        let out = &mut self.out;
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
            self.section(setup);
        }
        self.out.push_str("</w:pPr></w:p>");
    }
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

impl Writer<'_> {
    fn cell(&mut self, t: &Table, c: &Cell, row: usize) {
        let out = &mut self.out;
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
                self.paragraph(p, None);
            }
        } else {
            self.out.push_str("<w:p/>");
        }
        self.out.push_str("</w:tc>");
    }

    fn table(&mut self, t: &Table) {
        let out = &mut self.out;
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
            self.out.push_str("<w:tr><w:trPr>");
            if row == 0 && t.header {
                self.out.push_str("<w:tblHeader/>");
            }
            let _ = write!(
                self.out,
                r#"<w:trHeight w:val="{}" w:hRule="atLeast"/></w:trPr>"#,
                twips(*height)
            );
            for c in cells {
                self.cell(t, c, row);
            }
            self.out.push_str("</w:tr>");
        }
        self.out.push_str("</w:tbl>");
    }
}

/// The header and footer parts' relationship ids, by kind and page.
const MARGIN_PARTS: [(&str, &str, &str); 6] = [
    ("header", "default", "rIdHeader"),
    ("header", "first", "rIdHeaderFirst"),
    ("header", "even", "rIdHeaderEven"),
    ("footer", "default", "rIdFooter"),
    ("footer", "first", "rIdFooterFirst"),
    ("footer", "even", "rIdFooterEven"),
];

/// Which of `MARGIN_PARTS` the document has, with their lines and width.
fn margin_parts(m: &Margins) -> [Option<(&[MarginLine], f32)>; 6] {
    let [a, b, c] = band_parts(m.header.as_ref());
    let [d, e, f] = band_parts(m.footer.as_ref());
    [a, b, c, d, e, f]
}

fn band_parts(band: Option<&Margin>) -> [Option<(&[MarginLine], f32)>; 3] {
    band.map_or([None; 3], |b| {
        [
            Some((b.lines.as_slice(), b.width)),
            b.first.as_deref().map(|l| (l, b.width)),
            b.even.as_deref().map(|l| (l, b.width)),
        ]
    })
}

/// `word/document.xml`, written a piece at a time (`next`), so that the
/// whole of it never needs to be held: a document of thousands of pages is
/// hundreds of megabytes of XML. What it records on the way (its
/// relationships, its pictures) the other parts are written from.
pub struct Document {
    defaults: Defaults,
    package: Package,
    rels: Vec<Rel>,
    /// What the first section's properties add, until it is written.
    first: Option<(String, String)>,
    distances: Option<(f32, f32)>,
    /// The next block to write; `None` before the document's start.
    next: Option<usize>,
    done: bool,
}

impl Document {
    pub fn new(flow: &Flow) -> Self {
        let m = &flow.margins;
        let mut refs = String::new();
        let present = margin_parts(m).map(|p| p.is_some());
        for ((kind, page, id), here) in MARGIN_PARTS.iter().zip(present) {
            if here {
                let _ = write!(refs, r#"<w:{kind}Reference w:type="{page}" r:id="{id}"/>"#);
            }
        }
        let mut after = String::new();
        if let Some(start) = m.start {
            let _ = write!(after, r#"<w:pgNumType w:start="{start}"/>"#);
        }
        if present[1] || present[4] {
            after.push_str("<w:titlePg/>");
        }
        Document {
            defaults: defaults(&flow.paragraphs()),
            package: Package::default(),
            rels: Vec::new(),
            first: Some((refs, after)),
            distances: (m.header.is_some() || m.footer.is_some()).then(|| {
                let d = |x: Option<f32>, s: f32| x.unwrap_or(s);
                let s = flow.setups.first().copied().unwrap_or(DEFAULT);
                (
                    d(m.header.as_ref().map(|h| h.distance), s.top / 2.0),
                    d(m.footer.as_ref().map(|f| f.distance), s.bottom / 2.0),
                )
            }),
            next: None,
            done: false,
        }
    }

    /// The document's next piece: whole blocks, at least one, until `size`
    /// bytes or more are written; empty once the document is written whole.
    pub fn next(&mut self, flow: &Flow, fonts: &[Font], size: usize) -> String {
        if self.done {
            return String::new();
        }
        let (blocks, setups) = (&flow.blocks, &flow.setups);
        let mut w = Writer {
            // A piece passes `size` by up to a block; past a few megabytes, it grows.
            out: String::with_capacity(size.min(4 << 20).saturating_add(size.min(4 << 20) / 4)),
            fonts,
            defaults: &self.defaults,
            package: &mut self.package,
            rels: std::mem::take(&mut self.rels),
            first: self.first.take(),
            distances: self.distances,
        };
        let page = |b: &Block| match b {
            Block::Paragraph(p) => p.page,
            Block::Table(t) => t.page,
        };
        let mut i = match self.next {
            Some(i) => i,
            None => {
                let _ = write!(
                    w.out,
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}" xmlns:wp="{WP}"><w:body>"#
                );
                0
            }
        };
        // At least one block a call, so a piece is empty only at the end.
        while let Some(block) = blocks.get(i) {
            let setup = setups.get(page(block));
            let next = blocks.get(i + 1);
            let end = match (setup, next.and_then(|n| setups.get(page(n)))) {
                (Some(a), Some(b)) if !Writer::same_size(a, b) => Some(a),
                _ => None,
            };
            match block {
                Block::Paragraph(p) => w.paragraph(p, end),
                Block::Table(t) => {
                    let after_table = i > 0 && matches!(blocks.get(i - 1), Some(Block::Table(_)));
                    if t.page_break || t.before >= 2.0 || after_table {
                        w.spacer(t.page_break, t.before, None);
                    }
                    w.table(t);
                    if end.is_some() {
                        w.spacer(false, 1.0, end);
                    }
                }
            }
            i += 1;
            if w.out.len() >= size {
                break;
            }
        }
        if i >= blocks.len() {
            if blocks.is_empty() {
                w.out.push_str("<w:p/>");
            }
            let last = blocks
                .last()
                .and_then(|b| setups.get(page(b)))
                .or(setups.first())
                .copied()
                .unwrap_or(DEFAULT);
            w.section(&last);
            w.out.push_str("</w:body></w:document>");
            self.done = true;
        }
        self.next = Some(i);
        let Writer {
            out, rels, first, ..
        } = w;
        self.rels = rels;
        self.first = first;
        out
    }

    /// Whether the document is written whole.
    pub fn done(&self) -> bool {
        self.done
    }
}

const DEFAULT: Setup = Setup {
    width: 612.0,
    height: 792.0,
    top: 72.0,
    right: 72.0,
    bottom: 72.0,
    left: 72.0,
};

/// A header or footer part (`kind` is `hdr` or `ftr`) of `lines`, with
/// the tab stops that set its middle and right parts, and its
/// relationships.
fn margin(
    kind: &str,
    lines: &[MarginLine],
    width: f32,
    fonts: &[Font],
    defaults: &Defaults,
    package: &mut Package,
) -> (String, Vec<Rel>) {
    let mut w = Writer {
        out: String::with_capacity(lines.len() * 400 + 512),
        fonts,
        defaults,
        package,
        rels: Vec::new(),
        first: None,
        distances: None,
    };
    let _ = write!(
        w.out,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{kind} xmlns:w="{W}" xmlns:r="{R}" xmlns:wp="{WP}">"#
    );
    for line in lines {
        // A centre stop only for a middle part: left text running past
        // it would otherwise send the right part to the next line.
        w.out.push_str("<w:p><w:pPr><w:tabs>");
        if !line.center.is_empty() {
            let _ = write!(
                w.out,
                r#"<w:tab w:val="center" w:pos="{}"/>"#,
                twips(width / 2.0)
            );
        }
        let _ = write!(
            w.out,
            r#"<w:tab w:val="right" w:pos="{}"/></w:tabs></w:pPr>"#,
            twips(width)
        );
        w.pieces(&line.left);
        if !line.center.is_empty() {
            w.out.push_str("<w:r><w:tab/></w:r>");
            w.pieces(&line.center);
        }
        if !line.right.is_empty() {
            w.out.push_str("<w:r><w:tab/></w:r>");
            w.pieces(&line.right);
        }
        w.out.push_str("</w:p>");
    }
    if lines.is_empty() {
        w.out.push_str("<w:p/>");
    }
    let _ = write!(w.out, "</w:{kind}>");
    (w.out, w.rels)
}

impl Writer<'_> {
    fn pieces(&mut self, pieces: &[Piece]) {
        for piece in pieces {
            match piece {
                Piece::Text(r) => self.run(r),
                Piece::Field(r, field) => {
                    let instr = match field {
                        Field::Page => "PAGE",
                        Field::Pages => "NUMPAGES",
                    };
                    let _ = write!(self.out, r#"<w:fldSimple w:instr=" {instr} ">"#);
                    self.run(r);
                    self.out.push_str("</w:fldSimple>");
                }
                Piece::Figure(f) => self.drawing(f),
            }
        }
    }
}

/// A part's relationships: `fixed` ones, then its pictures and links.
fn rels(
    fixed: &str,
    rels: &[Rel],
    package: &Package,
    images: &[Option<Media>],
    links: &[String],
) -> String {
    let mut out = String::with_capacity(256 + rels.len() * 160);
    out.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
    out.push_str(fixed);
    for &rel in rels {
        match rel {
            Rel::Image(slot) => {
                let ext = package
                    .media
                    .get(slot)
                    .and_then(|&i| images.get(i))
                    .and_then(Option::as_ref)
                    .map_or("png", Media::extension);
                let _ = write!(
                    out,
                    r#"<Relationship Id="{}" Type="{R}/image" Target="media/image{}.{ext}"/>"#,
                    rel.id(),
                    slot + 1
                );
            }
            Rel::Link(l) => {
                let target = l
                    .checked_sub(1)
                    .and_then(|i| links.get(i as usize))
                    .map_or("", String::as_str);
                let _ = write!(
                    out,
                    r#"<Relationship Id="{}" Type="{R}/hyperlink" Target=""#,
                    rel.id()
                );
                escape(&mut out, target);
                out.push_str(r#"" TargetMode="External"/>"#);
            }
        }
    }
    out.push_str("</Relationships>");
    out
}

/// `[Content_Types].xml` for the parts present: pictures by extension,
/// and the header and footer parts named.
fn content_types(margins: &[(String, &str)]) -> String {
    let mut out = String::from(CONTENT_TYPES_START);
    for (name, kind) in margins {
        let _ = write!(
            out,
            r#"<Override PartName="/word/{name}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        );
    }
    out.push_str("</Types>");
    out
}

/// `word/numbering.xml`: a definition and an instance per list.
fn numbering(lists: &[List]) -> String {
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
fn styles(fonts: &[Font], defaults: &Defaults) -> String {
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

const CONTENT_TYPES_START: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#;

const PACKAGE_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

/// The document's own relationships, before its header, footer, pictures
/// and links.
const DOCUMENT_RELS: &str = r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>"#;

/// `word/settings.xml`: Word 2013 layout, so that a table's indent is to
/// its border, and even pages' own headers and footers when `even`.
fn settings(even: bool) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W}">{}<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#,
        if even { "<w:evenAndOddHeaders/>" } else { "" }
    )
}

/// The Word package's parts but `word/document.xml`, once `document` is
/// written whole: each part's name and contents. Pictures written are taken
/// out of `images`.
pub fn package(
    flow: &Flow,
    fonts: &[Font],
    images: &mut [Option<Media>],
    links: &[String],
    document: Document,
) -> Vec<(String, Vec<u8>)> {
    let Document {
        defaults,
        mut package,
        rels: document_rels,
        ..
    } = document;
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    // The header and footer variants present, each a part.
    let mut fixed = String::from(DOCUMENT_RELS);
    let mut margins = Vec::new();
    let variants = margin_parts(&flow.margins);
    let even = variants.iter().skip(2).step_by(3).any(Option::is_some);
    for (i, ((kind, _, id), variant)) in MARGIN_PARTS.iter().zip(variants).enumerate() {
        let Some((lines, width)) = variant else {
            continue;
        };
        let name = format!("{kind}{}.xml", i % 3 + 1);
        let tag = if *kind == "header" { "hdr" } else { "ftr" };
        let (xml, rels) = margin(tag, lines, width, fonts, &defaults, &mut package);
        let _ = write!(
            fixed,
            r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{name}"/>"#
        );
        if !rels.is_empty() {
            let rels = self::rels("", &rels, &package, images, links);
            parts.push((format!("word/_rels/{name}.rels"), rels.into_bytes()));
        }
        parts.push((format!("word/{name}"), xml.into_bytes()));
        margins.push((name, *kind));
    }
    let rels = rels(&fixed, &document_rels, &package, images, links);
    let mut out: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".into(),
            content_types(&margins).into_bytes(),
        ),
        ("_rels/.rels".into(), PACKAGE_RELS.as_bytes().to_vec()),
        (
            "word/styles.xml".into(),
            styles(fonts, &defaults).into_bytes(),
        ),
        (
            "word/numbering.xml".into(),
            numbering(&flow.lists).into_bytes(),
        ),
        ("word/settings.xml".into(), settings(even).into_bytes()),
        ("word/_rels/document.xml.rels".into(), rels.into_bytes()),
    ];
    out.extend(parts);
    // Each picture written once, in the order the media parts are named.
    for (slot, &image) in package.media.iter().enumerate() {
        if let Some(media) = images.get_mut(image).and_then(Option::take) {
            let name = format!("word/media/image{}.{}", slot + 1, media.extension());
            out.push((name, media.data));
        }
    }
    out
}
