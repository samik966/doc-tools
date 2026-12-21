//! Paragraph and run properties, and style resolution in ECMA-376 order
//! (§17.7.2): document defaults, then the paragraph style's chain, then the
//! character style's chain, then direct formatting. Toggle properties
//! (bold, italic, caps, …) set by both a paragraph and a character style
//! cancel out (§17.7.3).

use crate::table::{Format, Part, TableStyle};
use crate::xml::{Element, Ns};
use std::collections::HashMap;
use typeset::model::{Align, Baseline, LineSpacing};

/// Longest `basedOn` chain followed; guards against cycles.
const MAX_CHAIN: usize = 32;

/// An integer attribute: Word writes lengths, sizes and line values as
/// whole numbers of their unit.
pub fn number(value: &str) -> Option<f32> {
    value.trim().parse::<i32>().ok().map(|v| v as f32)
}

/// A universal measure such as `12pt` or `210mm`, in points. ISO 29500
/// allows one wherever a twips or half-point measure is expected (§22.9.2.15).
fn universal(value: &str) -> Option<f32> {
    let value = value.trim();
    let (digits, per_unit) = [
        ("mm", 72.0 / 25.4),
        ("cm", 72.0 / 2.54),
        ("in", 72.0),
        ("pt", 1.0),
        ("pc", 12.0),
        ("pi", 12.0),
    ]
    .into_iter()
    .find_map(|(unit, points)| value.strip_suffix(unit).map(|d| (d, points)))?;
    Some(decimal(digits)? * per_unit)
}

/// `-12.5` and the like, without float parsing (which costs ~15 KB of wasm).
fn decimal(value: &str) -> Option<f32> {
    let (negative, value) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() && fraction.is_empty() || !digits(whole) || !digits(fraction) {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u32>().ok()?
    };
    // Four decimal places are more than any measure needs.
    let places = fraction.get(..fraction.len().min(4)).unwrap_or("");
    let fraction = if places.is_empty() {
        0
    } else {
        places.parse::<u32>().ok()?
    };
    let scale = 10u32.pow(places.len() as u32);
    let n = whole as f32 + fraction as f32 / scale as f32;
    Some(if negative { -n } else { n })
}

/// A twips measure (twentieths of a point) in points.
pub fn twips(value: &str) -> Option<f32> {
    universal(value).or_else(|| number(value).map(|v| v / 20.0))
}

/// A half-point measure in points.
fn half_points(value: &str) -> Option<f32> {
    universal(value).or_else(|| number(value).map(|v| v / 2.0))
}

/// An on/off property: present means on, unless `w:val` is false.
pub fn on_off(element: &Element) -> bool {
    !matches!(element.val(), Some("0" | "false" | "off"))
}

pub fn hex_color(value: &str) -> Option<[u8; 3]> {
    let v = u32::from_str_radix(value.get(..6)?, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn highlight(name: &str) -> Option<[u8; 3]> {
    Some(match name {
        "yellow" => [0xFF, 0xFF, 0x00],
        "green" => [0x00, 0xFF, 0x00],
        "cyan" => [0x00, 0xFF, 0xFF],
        "magenta" => [0xFF, 0x00, 0xFF],
        "blue" => [0x00, 0x00, 0xFF],
        "red" => [0xFF, 0x00, 0x00],
        "darkBlue" => [0x00, 0x00, 0x80],
        "darkCyan" => [0x00, 0x80, 0x80],
        "darkGreen" => [0x00, 0x80, 0x00],
        "darkMagenta" => [0x80, 0x00, 0x80],
        "darkRed" => [0x80, 0x00, 0x00],
        "darkYellow" => [0x80, 0x80, 0x00],
        "darkGray" => [0x80, 0x80, 0x80],
        "lightGray" => [0xC0, 0xC0, 0xC0],
        "black" => [0x00, 0x00, 0x00],
        "white" => [0xFF, 0xFF, 0xFF],
        _ => return None,
    })
}

/// Which font a run asks for: a name, or the theme's heading or body font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontRef {
    Named(String),
    Major,
    Minor,
}

/// Run properties as written: `None` means "not set here".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunProps {
    pub font: Option<FontRef>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub strike: Option<bool>,
    pub vanish: Option<bool>,
    pub size: Option<f32>,
    /// `Some(None)` is automatic: black, or white on a dark background.
    pub color: Option<Option<[u8; 3]>>,
    pub underline: Option<bool>,
    pub baseline: Option<Baseline>,
    pub highlight: Option<Option<[u8; 3]>>,
    pub shading: Option<Option<[u8; 3]>>,
    pub spacing: Option<f32>,
}

impl RunProps {
    pub fn parse(rpr: &Element) -> RunProps {
        let mut p = RunProps::default();
        for e in rpr.elements().filter(|e| e.ns == Ns::W) {
            match e.name.as_str() {
                "rFonts" => {
                    let theme = ["asciiTheme", "hAnsiTheme"]
                        .iter()
                        .find_map(|k| e.attr(Ns::W, k));
                    p.font = match theme {
                        Some(t) if t.starts_with("major") => Some(FontRef::Major),
                        Some(t) if t.starts_with("minor") => Some(FontRef::Minor),
                        _ => ["ascii", "hAnsi"]
                            .iter()
                            .find_map(|k| e.attr(Ns::W, k))
                            .map(|n| FontRef::Named(n.to_string())),
                    }
                    .or(p.font);
                }
                "b" => p.bold = Some(on_off(e)),
                "i" => p.italic = Some(on_off(e)),
                "caps" => p.caps = Some(on_off(e)),
                "smallCaps" => p.small_caps = Some(on_off(e)),
                "strike" | "dstrike" => p.strike = Some(on_off(e)),
                "vanish" => p.vanish = Some(on_off(e)),
                "sz" => p.size = e.val().and_then(half_points),
                "color" => p.color = e.val().map(hex_color),
                "u" => p.underline = Some(e.val() != Some("none")),
                "vertAlign" => {
                    p.baseline = match e.val() {
                        Some("superscript") => Some(Baseline::Superscript),
                        Some("subscript") => Some(Baseline::Subscript),
                        _ => Some(Baseline::Normal),
                    }
                }
                "highlight" => p.highlight = Some(e.val().and_then(highlight)),
                "shd" => p.shading = Some(e.attr(Ns::W, "fill").and_then(hex_color)),
                "spacing" => p.spacing = e.val().and_then(twips),
                _ => {}
            }
        }
        p
    }

    /// `self` with `over`'s set values on top.
    pub fn overlay(&self, over: &RunProps) -> RunProps {
        RunProps {
            font: over.font.clone().or_else(|| self.font.clone()),
            bold: over.bold.or(self.bold),
            italic: over.italic.or(self.italic),
            caps: over.caps.or(self.caps),
            small_caps: over.small_caps.or(self.small_caps),
            strike: over.strike.or(self.strike),
            vanish: over.vanish.or(self.vanish),
            size: over.size.or(self.size),
            color: over.color.or(self.color),
            underline: over.underline.or(self.underline),
            baseline: over.baseline.or(self.baseline),
            highlight: over.highlight.or(self.highlight),
            shading: over.shading.or(self.shading),
            spacing: over.spacing.or(self.spacing),
        }
    }

    /// Defaults, a paragraph style and a character style combined: values
    /// of the styles override the defaults, and toggles set by both styles cancel.
    fn combine(defaults: &RunProps, paragraph: &RunProps, character: &RunProps) -> RunProps {
        let toggle = |d: Option<bool>, p: Option<bool>, c: Option<bool>| match (p, c) {
            (None, None) => d,
            (Some(v), None) | (None, Some(v)) => Some(v),
            (Some(a), Some(b)) => Some(a != b),
        };
        let mut out = defaults.overlay(paragraph).overlay(character);
        out.bold = toggle(defaults.bold, paragraph.bold, character.bold);
        out.italic = toggle(defaults.italic, paragraph.italic, character.italic);
        out.caps = toggle(defaults.caps, paragraph.caps, character.caps);
        out.small_caps = toggle(
            defaults.small_caps,
            paragraph.small_caps,
            character.small_caps,
        );
        out.strike = toggle(defaults.strike, paragraph.strike, character.strike);
        out.vanish = toggle(defaults.vanish, paragraph.vanish, character.vanish);
        out
    }
}

/// Paragraph properties as written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParaProps {
    pub style: Option<String>,
    pub align: Option<Align>,
    pub indent_left: Option<f32>,
    pub indent_right: Option<f32>,
    /// Positive: first-line indent; negative: hanging indent.
    pub first_line: Option<f32>,
    pub space_before: Option<f32>,
    pub space_after: Option<f32>,
    pub line: Option<LineSpacing>,
    pub contextual_spacing: Option<bool>,
    pub page_break_before: Option<bool>,
    pub widow_control: Option<bool>,
    pub keep_next: Option<bool>,
    pub keep_lines: Option<bool>,
    /// Outline level, 0–8; 9 is body text.
    pub outline: Option<u8>,
    /// The list (`w:numId`; `0` takes the paragraph out of one).
    pub num_id: Option<String>,
    /// The list level, 0–8.
    pub level: Option<u8>,
    /// Custom tab stops, including `Clear` entries that remove inherited ones.
    pub tabs: Vec<Tab>,
}

/// A custom tab stop as written (§17.3.1.37).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tab {
    /// From the left text margin, in points.
    pub pos: f32,
    pub kind: TabKind,
    pub leader: Option<char>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabKind {
    Left,
    Center,
    Right,
    Decimal,
    /// Removes an inherited stop at the same position.
    Clear,
}

/// Tab stops after `over` is applied to `base`: same-position stops are
/// replaced, `Clear` removes them.
fn merge_tabs(base: &[Tab], over: &[Tab]) -> Vec<Tab> {
    // Kept in position order by insertion: lists are short, and a sort
    // routine costs more wasm than it saves.
    let mut tabs: Vec<Tab> = Vec::with_capacity(base.len() + over.len());
    for tab in base.iter().chain(over) {
        tabs.retain(|t| (t.pos - tab.pos).abs() > 0.5);
        if tab.kind != TabKind::Clear {
            let at = tabs
                .iter()
                .position(|t| t.pos > tab.pos)
                .unwrap_or(tabs.len());
            tabs.insert(at, *tab);
        }
    }
    tabs
}

impl ParaProps {
    pub fn parse(ppr: &Element) -> ParaProps {
        let mut p = ParaProps::default();
        for e in ppr.elements().filter(|e| e.ns == Ns::W) {
            match e.name.as_str() {
                "pStyle" => p.style = e.val().map(str::to_string),
                "jc" => {
                    p.align = e.val().map(|v| match v {
                        "center" => Align::Center,
                        "right" | "end" => Align::Right,
                        "both" | "distribute" | "thaiDistribute" | "lowKashida"
                        | "mediumKashida" | "highKashida" => Align::Justify,
                        _ => Align::Left,
                    })
                }
                "ind" => {
                    let attr = |names: &[&str]| {
                        names.iter().find_map(|k| e.attr(Ns::W, k)).and_then(twips)
                    };
                    p.indent_left = attr(&["left", "start"]).or(p.indent_left);
                    p.indent_right = attr(&["right", "end"]).or(p.indent_right);
                    if let Some(h) = attr(&["hanging"]) {
                        p.first_line = Some(-h);
                    } else if let Some(f) = attr(&["firstLine"]) {
                        p.first_line = Some(f);
                    }
                }
                "spacing" => {
                    let auto = |k: &str| matches!(e.attr(Ns::W, k), Some("1" | "true" | "on"));
                    // HTML-style automatic spacing is 14 pt in Word.
                    p.space_before = if auto("beforeAutospacing") {
                        Some(14.0)
                    } else {
                        e.attr(Ns::W, "before").and_then(twips).or(p.space_before)
                    };
                    p.space_after = if auto("afterAutospacing") {
                        Some(14.0)
                    } else {
                        e.attr(Ns::W, "after").and_then(twips).or(p.space_after)
                    };
                    if let Some(line) = e.attr(Ns::W, "line") {
                        p.line = match e.attr(Ns::W, "lineRule") {
                            Some("exact") => twips(line).map(|h| LineSpacing::Exact(h.abs())),
                            Some("atLeast") => twips(line).map(LineSpacing::AtLeast),
                            _ => number(line).map(|l| LineSpacing::Multiple(l / 240.0)),
                        }
                        .or(p.line);
                    }
                }
                "contextualSpacing" => p.contextual_spacing = Some(on_off(e)),
                "pageBreakBefore" => p.page_break_before = Some(on_off(e)),
                "widowControl" => p.widow_control = Some(on_off(e)),
                "keepNext" => p.keep_next = Some(on_off(e)),
                "keepLines" => p.keep_lines = Some(on_off(e)),
                "outlineLvl" => {
                    p.outline = e
                        .val()
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .and_then(|l| u8::try_from(l.min(9)).ok());
                }
                "numPr" => {
                    if let Some(id) = e.child(Ns::W, "numId").and_then(Element::val) {
                        p.num_id = Some(id.to_string());
                    }
                    if let Some(level) = e.child(Ns::W, "ilvl").and_then(Element::val) {
                        p.level = level
                            .trim()
                            .parse::<u32>()
                            .ok()
                            .and_then(|l| u8::try_from(l.min(8)).ok());
                    }
                }
                "tabs" => {
                    for tab in e.children_named(Ns::W, "tab") {
                        let kind = match tab.val() {
                            Some("center") => TabKind::Center,
                            Some("right" | "end") => TabKind::Right,
                            Some("decimal") => TabKind::Decimal,
                            Some("clear") => TabKind::Clear,
                            // Bar tabs draw a rule and don't move text.
                            Some("bar") => continue,
                            _ => TabKind::Left,
                        };
                        let leader = match tab.attr(Ns::W, "leader") {
                            Some("dot") => Some('.'),
                            Some("hyphen") => Some('-'),
                            // A heavy rule is drawn as the plain one.
                            Some("underscore" | "heavy") => Some('_'),
                            Some("middleDot") => Some('·'),
                            _ => None,
                        };
                        if let Some(pos) = tab.attr(Ns::W, "pos").and_then(twips) {
                            p.tabs.push(Tab { pos, kind, leader });
                        }
                    }
                }
                _ => {}
            }
        }
        p
    }

    pub fn overlay(&self, over: &ParaProps) -> ParaProps {
        ParaProps {
            style: over.style.clone().or_else(|| self.style.clone()),
            align: over.align.or(self.align),
            indent_left: over.indent_left.or(self.indent_left),
            indent_right: over.indent_right.or(self.indent_right),
            first_line: over.first_line.or(self.first_line),
            space_before: over.space_before.or(self.space_before),
            space_after: over.space_after.or(self.space_after),
            line: over.line.or(self.line),
            contextual_spacing: over.contextual_spacing.or(self.contextual_spacing),
            page_break_before: over.page_break_before.or(self.page_break_before),
            widow_control: over.widow_control.or(self.widow_control),
            keep_next: over.keep_next.or(self.keep_next),
            keep_lines: over.keep_lines.or(self.keep_lines),
            outline: over.outline.or(self.outline),
            num_id: over.num_id.clone().or_else(|| self.num_id.clone()),
            level: over.level.or(self.level),
            tabs: merge_tabs(&self.tabs, &over.tabs),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Paragraph,
    Character,
    Numbering,
    Table,
    Other,
}

#[derive(Debug, Clone)]
struct Style {
    kind: Kind,
    based_on: Option<String>,
    para: ParaProps,
    run: RunProps,
    /// A table style's formatting, its paragraph and run properties included.
    table: Option<Box<TableStyle>>,
}

/// The styles part: defaults and named styles.
#[derive(Debug, Clone, Default)]
pub struct Styles {
    run_defaults: RunProps,
    para_defaults: ParaProps,
    styles: HashMap<String, Style>,
    default_paragraph: Option<String>,
    default_character: Option<String>,
    default_table: Option<String>,
}

impl Styles {
    pub fn parse(root: &Element) -> Styles {
        let mut styles = Styles::default();
        if let Some(defaults) = root.child(Ns::W, "docDefaults") {
            if let Some(rpr) = defaults
                .child(Ns::W, "rPrDefault")
                .and_then(|d| d.child(Ns::W, "rPr"))
            {
                styles.run_defaults = RunProps::parse(rpr);
            }
            if let Some(ppr) = defaults
                .child(Ns::W, "pPrDefault")
                .and_then(|d| d.child(Ns::W, "pPr"))
            {
                styles.para_defaults = ParaProps::parse(ppr);
            }
        }
        for style in root.children_named(Ns::W, "style") {
            let Some(id) = style.attr(Ns::W, "styleId") else {
                continue;
            };
            let kind = match style.attr(Ns::W, "type") {
                Some("paragraph") => Kind::Paragraph,
                Some("character") => Kind::Character,
                Some("numbering") => Kind::Numbering,
                Some("table") => Kind::Table,
                _ => Kind::Other,
            };
            if matches!(style.attr(Ns::W, "default"), Some("1" | "true" | "on")) {
                match kind {
                    Kind::Paragraph => styles.default_paragraph = Some(id.to_string()),
                    Kind::Character => styles.default_character = Some(id.to_string()),
                    Kind::Table => styles.default_table = Some(id.to_string()),
                    Kind::Numbering | Kind::Other => {}
                }
            }
            styles.styles.insert(
                id.to_string(),
                Style {
                    kind,
                    based_on: style
                        .child(Ns::W, "basedOn")
                        .and_then(Element::val)
                        .map(str::to_string),
                    para: style
                        .child(Ns::W, "pPr")
                        .map(ParaProps::parse)
                        .unwrap_or_default(),
                    run: style
                        .child(Ns::W, "rPr")
                        .map(RunProps::parse)
                        .unwrap_or_default(),
                    table: (kind == Kind::Table).then(|| {
                        let parts = style
                            .children_named(Ns::W, "tblStylePr")
                            .filter_map(|e| {
                                Some((Part::parse(e.attr(Ns::W, "type")?)?, Format::parse(e)))
                            })
                            .collect();
                        Box::new(TableStyle {
                            whole: Format::parse(style),
                            parts,
                        })
                    }),
                },
            );
        }
        styles
    }

    /// A style's properties with its `basedOn` ancestors underneath.
    fn chain(&self, id: Option<&str>, kind: Kind) -> (ParaProps, RunProps) {
        let mut para = ParaProps::default();
        let mut run = RunProps::default();
        for style in self.lineage(id, kind) {
            para = para.overlay(&style.para);
            run = run.overlay(&style.run);
        }
        (para, run)
    }

    /// A style and its `basedOn` ancestors, the furthest first.
    fn lineage(&self, id: Option<&str>, kind: Kind) -> Vec<&Style> {
        let mut ids = Vec::new();
        let mut next = id.map(str::to_string);
        while let Some(current) = next {
            let Some(style) = self.styles.get(&current).filter(|s| s.kind == kind) else {
                break;
            };
            if ids.len() >= MAX_CHAIN || ids.contains(&current) {
                break;
            }
            next = style.based_on.clone();
            ids.push(current);
        }
        ids.iter()
            .rev()
            .filter_map(|id| self.styles.get(id))
            .collect()
    }

    /// A table's style through its chain: the one it names, or the default.
    pub fn table(&self, id: Option<&str>) -> TableStyle {
        let id = id
            .filter(|id| self.styles.get(*id).is_some_and(|s| s.kind == Kind::Table))
            .or(self.default_table.as_deref());
        let mut out = TableStyle::default();
        for style in self.lineage(id, Kind::Table) {
            if let Some(table) = &style.table {
                out = out.overlay(table);
            }
        }
        out
    }

    /// Numbering styles and the list each names, for `w:numStyleLink`.
    pub fn numbering_styles(&self) -> Vec<(String, String)> {
        self.styles
            .iter()
            .filter(|(_, s)| s.kind == Kind::Numbering)
            .filter_map(|(id, s)| Some((id.clone(), s.para.num_id.clone()?)))
            .collect()
    }

    /// The paragraph style a paragraph uses: its own, or the default.
    pub fn paragraph_style<'a>(&'a self, direct: &'a ParaProps) -> Option<&'a str> {
        direct
            .style
            .as_deref()
            .filter(|id| self.styles.contains_key(*id))
            .or(self.default_paragraph.as_deref())
    }

    /// Paragraph properties of a paragraph with these direct properties,
    /// in a table cell with `table` from its table style.
    pub fn paragraph(&self, direct: &ParaProps, table: &ParaProps) -> ParaProps {
        self.paragraph_in_list(direct, &ParaProps::default(), table)
    }

    /// The paragraph style's properties with a table style's: the table
    /// style overrides only the document's default paragraph style, as in
    /// Word.
    fn with_table<T: Clone>(
        &self,
        id: Option<&str>,
        style: T,
        table: &T,
        overlay: fn(&T, &T) -> T,
    ) -> T {
        if id.is_some() && id == self.default_paragraph.as_deref() {
            overlay(&style, table)
        } else {
            overlay(table, &style)
        }
    }

    /// As [`Styles::paragraph`], with a list level's properties: between
    /// the style and direct formatting when the paragraph itself names the
    /// list, below the style when the style does (§17.7.2).
    pub fn paragraph_in_list(
        &self,
        direct: &ParaProps,
        level: &ParaProps,
        table: &ParaProps,
    ) -> ParaProps {
        let id = self.paragraph_style(direct);
        let (style, _) = self.chain(id, Kind::Paragraph);
        let style = self.with_table(id, style, table, ParaProps::overlay);
        if direct.num_id.is_some() {
            self.para_defaults.overlay(&style).overlay(level)
        } else {
            self.para_defaults.overlay(level).overlay(&style)
        }
        .overlay(direct)
    }

    /// Run properties of a run in a paragraph with these direct properties.
    pub fn run(
        &self,
        paragraph: &ParaProps,
        character_style: Option<&str>,
        direct: &RunProps,
        table: &RunProps,
    ) -> RunProps {
        let id = self.paragraph_style(paragraph);
        let (_, para_run) = self.chain(id, Kind::Paragraph);
        let para_run = self.with_table(id, para_run, table, RunProps::overlay);
        let (_, char_run) = self.chain(
            character_style.or(self.default_character.as_deref()),
            Kind::Character,
        );
        RunProps::combine(&self.run_defaults, &para_run, &char_run).overlay(direct)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::xml::parse;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    fn styles(body: &str) -> Styles {
        Styles::parse(
            &parse(
                format!("<w:styles {W}>{body}</w:styles>").as_bytes(),
                "styles",
            )
            .unwrap(),
        )
    }

    fn element(xml: &str) -> Element {
        parse(format!("<w:x {W}>{xml}</w:x>").as_bytes(), "test").unwrap()
    }

    const SHEET: &str = r#"
        <w:docDefaults>
          <w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault>
          <w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault>
        </w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
        <w:style w:type="paragraph" w:styleId="Heading1"><w:basedOn w:val="Normal"/>
          <w:pPr><w:keepNext/><w:spacing w:before="240" w:after="0"/></w:pPr>
          <w:rPr><w:rFonts w:asciiTheme="majorHAnsi"/><w:b/><w:sz w:val="32"/><w:color w:val="2F5496"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Quote"><w:basedOn w:val="Heading1"/><w:pPr><w:jc w:val="center"/><w:ind w:left="864" w:hanging="360"/></w:pPr></w:style>
        <w:style w:type="character" w:styleId="Strong"><w:rPr><w:b/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Loop"><w:basedOn w:val="Loop"/></w:style>"#;

    #[test]
    fn resolves_defaults_and_based_on_chains() {
        let s = styles(SHEET);
        let normal = s.paragraph(&ParaProps::default(), &ParaProps::default());
        assert_eq!(
            (normal.space_after, normal.line),
            (Some(8.0), Some(LineSpacing::Multiple(259.0 / 240.0)))
        );
        let quote = s.paragraph(
            &ParaProps {
                style: Some("Quote".into()),
                ..ParaProps::default()
            },
            &ParaProps::default(),
        );
        assert_eq!(
            (quote.align, quote.space_before, quote.space_after),
            (Some(Align::Center), Some(12.0), Some(0.0))
        );
        assert_eq!(
            (quote.indent_left, quote.first_line),
            (Some(43.2), Some(-18.0))
        );
        let run = s.run(
            &ParaProps {
                style: Some("Quote".into()),
                ..ParaProps::default()
            },
            None,
            &RunProps::default(),
            &RunProps::default(),
        );
        assert_eq!(
            (run.font, run.size, run.bold, run.color),
            (
                Some(FontRef::Major),
                Some(16.0),
                Some(true),
                Some(Some([0x2F, 0x54, 0x96]))
            )
        );
        // A style based on itself doesn't loop.
        assert_eq!(
            s.paragraph(
                &ParaProps {
                    style: Some("Loop".into()),
                    ..ParaProps::default()
                },
                &ParaProps::default()
            )
            .space_after,
            Some(8.0)
        );
    }

    #[test]
    fn toggles_cancel_between_paragraph_and_character_styles() {
        let s = styles(SHEET);
        let heading = ParaProps {
            style: Some("Heading1".into()),
            ..ParaProps::default()
        };
        assert_eq!(
            s.run(
                &heading,
                Some("Strong"),
                &RunProps::default(),
                &RunProps::default()
            )
            .bold,
            Some(false)
        );
        assert_eq!(
            s.run(
                &ParaProps::default(),
                Some("Strong"),
                &RunProps::default(),
                &RunProps::default()
            )
            .bold,
            Some(true)
        );
        // Direct formatting is absolute.
        let direct = RunProps {
            bold: Some(true),
            ..RunProps::default()
        };
        assert_eq!(
            s.run(&heading, Some("Strong"), &direct, &RunProps::default())
                .bold,
            Some(true)
        );
    }

    #[test]
    fn parses_run_properties() {
        let p = RunProps::parse(&element(
            r#"<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:b w:val="0"/><w:i/><w:u w:val="single"/><w:vertAlign w:val="superscript"/><w:highlight w:val="yellow"/><w:color w:val="auto"/><w:spacing w:val="-10"/>"#,
        ));
        assert_eq!(p.font, Some(FontRef::Named("Arial".into())));
        assert_eq!(
            (p.bold, p.italic, p.underline),
            (Some(false), Some(true), Some(true))
        );
        assert_eq!(
            (p.baseline, p.highlight, p.color, p.spacing),
            (
                Some(Baseline::Superscript),
                Some(Some([0xFF, 0xFF, 0])),
                Some(None),
                Some(-0.5)
            )
        );
        let none = RunProps::parse(&element(r#"<w:u w:val="none"/>"#));
        assert_eq!(none.underline, Some(false));
    }

    #[test]
    fn reads_universal_measures() {
        assert_eq!(twips("240"), Some(12.0));
        assert_eq!(twips("12pt"), Some(12.0));
        assert_eq!(twips("1in"), Some(72.0));
        assert!((twips("210mm").unwrap() - 595.28).abs() < 0.01);
        assert_eq!(half_points("1pc"), Some(12.0));
        assert_eq!(half_points("22"), Some(11.0));
        assert_eq!(twips("12px"), None);
        assert_eq!(twips("-1.5pt"), Some(-1.5));
        assert_eq!(twips(".5in"), Some(36.0));
        assert_eq!(twips("1.2.3pt"), None);
    }

    #[test]
    fn parses_paragraph_properties() {
        let p = ParaProps::parse(&element(
            r#"<w:jc w:val="both"/><w:ind w:start="720" w:firstLine="360"/><w:spacing w:before="0" w:beforeAutospacing="1" w:line="300" w:lineRule="exact"/><w:widowControl w:val="0"/>"#,
        ));
        assert_eq!(
            (p.align, p.indent_left, p.first_line),
            (Some(Align::Justify), Some(36.0), Some(18.0))
        );
        assert_eq!(
            (p.space_before, p.line, p.widow_control),
            (Some(14.0), Some(LineSpacing::Exact(15.0)), Some(false))
        );
    }
}
