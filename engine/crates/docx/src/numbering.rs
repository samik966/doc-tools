//! Lists (`word/numbering.xml`, ECMA-376 §17.9): resolves a paragraph's list
//! and level to the label drawn before it, keeping the counters.
//!
//! Counters belong to the abstract definition, so lists that share one
//! continue each other's numbering, as in Word; a `w:num` with a start
//! override restarts the level the first time it is used.

use crate::styles::{ParaProps, RunProps};
use crate::xml::{Element, Ns};
use std::collections::HashMap;
use typeset::model::NumberFormat;

const LEVELS: usize = 9;
/// Longest `numStyleLink` chain followed.
const MAX_LINKS: usize = 4;

/// How a level writes its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Decimal,
    DecimalZero,
    LowerLetter,
    UpperLetter,
    LowerRoman,
    UpperRoman,
    Ordinal,
    CardinalText,
    OrdinalText,
    Hex,
    Chicago,
    NumberInDash,
    RussianLower,
    RussianUpper,
    Bullet,
    None,
}

/// What follows the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suffix {
    Tab,
    Space,
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Level {
    pub start: u32,
    pub format: Format,
    /// The label template, e.g. `%1.%2.`.
    pub text: String,
    pub suffix: Suffix,
    /// Restart after this level (1-based) is used; 0 never restarts.
    pub restart: Option<u32>,
    /// Write every level's number as decimal (legal numbering).
    pub legal: bool,
    pub para: ParaProps,
    pub run: RunProps,
    /// The format wasn't one of the above and is written as decimal.
    pub unsupported: bool,
}

impl Default for Level {
    fn default() -> Self {
        Level {
            start: 1,
            format: Format::Decimal,
            text: String::new(),
            suffix: Suffix::Tab,
            restart: None,
            legal: false,
            para: ParaProps::default(),
            run: RunProps::default(),
            unsupported: false,
        }
    }
}

impl Level {
    fn parse(e: &Element) -> Level {
        let val = |name: &str| e.child(Ns::W, name).and_then(Element::val);
        let (format, unsupported) = match val("numFmt").unwrap_or("decimal") {
            "decimal" => (Format::Decimal, false),
            "decimalZero" => (Format::DecimalZero, false),
            "lowerLetter" => (Format::LowerLetter, false),
            "upperLetter" => (Format::UpperLetter, false),
            "lowerRoman" => (Format::LowerRoman, false),
            "upperRoman" => (Format::UpperRoman, false),
            "ordinal" => (Format::Ordinal, false),
            "cardinalText" => (Format::CardinalText, false),
            "ordinalText" => (Format::OrdinalText, false),
            "hex" => (Format::Hex, false),
            "chicago" => (Format::Chicago, false),
            "numberInDash" => (Format::NumberInDash, false),
            "russianLower" => (Format::RussianLower, false),
            "russianUpper" => (Format::RussianUpper, false),
            // The same digits, at the width the fonts give them.
            "decimalHalfWidth" => (Format::Decimal, false),
            "bullet" => (Format::Bullet, false),
            "none" => (Format::None, false),
            _ => (Format::Decimal, true),
        };
        Level {
            start: val("start")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(1),
            format,
            text: val("lvlText").unwrap_or("").to_string(),
            suffix: match val("suff") {
                Some("space") => Suffix::Space,
                Some("nothing") => Suffix::Nothing,
                _ => Suffix::Tab,
            },
            restart: val("lvlRestart").and_then(|v| v.trim().parse().ok()),
            legal: e
                .child(Ns::W, "isLgl")
                .is_some_and(|l| !matches!(l.val(), Some("0" | "false" | "off"))),
            para: e
                .child(Ns::W, "pPr")
                .map(ParaProps::parse)
                .unwrap_or_default(),
            run: e
                .child(Ns::W, "rPr")
                .map(RunProps::parse)
                .unwrap_or_default(),
            unsupported,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Abstract {
    /// Levels by `ilvl`; `None` where the abstract doesn't define one.
    levels: Vec<Option<Level>>,
    /// Defined by a numbering style instead (`w:numStyleLink`).
    style_link: Option<String>,
    /// The numbering style this definition provides (`w:styleLink`).
    style: Option<String>,
    /// The current number at each level; lists that share the definition
    /// share these.
    counters: [Option<u32>; LEVELS],
}

#[derive(Debug, Clone, Default)]
struct Num {
    abstract_id: String,
    /// Per level: a start override, and a replacement level.
    overrides: Vec<(u8, Option<u32>, Option<Level>)>,
    /// Levels whose start override has been applied, one bit each.
    started: u16,
}

impl Num {
    fn override_of(&self, level: u8) -> Option<(Option<u32>, Option<&Level>)> {
        self.overrides
            .iter()
            .find(|o| o.0 == level)
            .map(|(_, start, replaced)| (*start, replaced.as_ref()))
    }
}

/// A paragraph's label.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub suffix: Suffix,
}

/// The numbering part, with the counters of the lists used so far.
#[derive(Debug, Clone, Default)]
pub struct Numbering {
    abstracts: HashMap<String, Abstract>,
    nums: HashMap<String, Num>,
    /// Numbering style id and the num it names (from styles.xml).
    style_nums: Vec<(String, String)>,
}

impl Numbering {
    /// `style_nums` maps numbering styles to the `numId` in their `w:numPr`.
    pub fn parse(root: &Element, style_nums: Vec<(String, String)>) -> Numbering {
        let mut numbering = Numbering {
            style_nums,
            ..Numbering::default()
        };
        for a in root.children_named(Ns::W, "abstractNum") {
            let Some(id) = a.attr(Ns::W, "abstractNumId") else {
                continue;
            };
            let mut levels: Vec<Option<Level>> = (0..LEVELS).map(|_| None).collect();
            for lvl in a.children_named(Ns::W, "lvl") {
                if let Some(slot) = lvl
                    .attr(Ns::W, "ilvl")
                    .and_then(|i| i.trim().parse::<u32>().ok())
                    .and_then(|i| usize::try_from(i).ok())
                    .and_then(|i| levels.get_mut(i))
                {
                    *slot = Some(Level::parse(lvl));
                }
            }
            let link = |name: &str| {
                a.child(Ns::W, name)
                    .and_then(Element::val)
                    .map(str::to_string)
            };
            numbering.abstracts.insert(
                id.to_string(),
                Abstract {
                    levels,
                    style_link: link("numStyleLink"),
                    style: link("styleLink"),
                    counters: [None; LEVELS],
                },
            );
        }
        for n in root.children_named(Ns::W, "num") {
            let (Some(id), Some(abstract_id)) = (
                n.attr(Ns::W, "numId"),
                n.child(Ns::W, "abstractNumId").and_then(Element::val),
            ) else {
                continue;
            };
            let mut overrides: Vec<(u8, Option<u32>, Option<Level>)> = Vec::new();
            for o in n.children_named(Ns::W, "lvlOverride") {
                let Some(level) = o
                    .attr(Ns::W, "ilvl")
                    .and_then(|i| i.trim().parse::<u32>().ok())
                    .and_then(|i| u8::try_from(i).ok())
                    .filter(|&i| usize::from(i) < LEVELS)
                else {
                    continue;
                };
                let start = o
                    .child(Ns::W, "startOverride")
                    .and_then(Element::val)
                    .and_then(|v| v.trim().parse().ok());
                let replaced = o.child(Ns::W, "lvl").map(Level::parse);
                overrides.retain(|o| o.0 != level);
                overrides.push((level, start, replaced));
            }
            numbering.nums.insert(
                id.to_string(),
                Num {
                    abstract_id: abstract_id.to_string(),
                    overrides,
                    started: 0,
                },
            );
        }
        numbering
    }

    /// The abstract definition a num uses, following numbering styles.
    fn abstract_of<'s>(&'s self, num: &'s Num) -> Option<(&'s str, &'s Abstract)> {
        let mut id = num.abstract_id.as_str();
        for _ in 0..MAX_LINKS {
            let a = self.abstracts.get(id)?;
            let Some(style) = &a.style_link else {
                return Some((id, a));
            };
            // The style names a num whose abstract carries the levels.
            let linked = self
                .style_nums
                .iter()
                .find(|(s, _)| s == style)
                .and_then(|(_, n)| self.nums.get(n))
                .map(|n| n.abstract_id.as_str())
                .or_else(|| {
                    self.abstracts
                        .iter()
                        .find(|(_, a)| a.style.as_deref() == Some(style.as_str()))
                        .map(|(id, _)| id.as_str())
                })?;
            if linked == id {
                return Some((id, a));
            }
            id = linked;
        }
        None
    }

    /// The level definition for a paragraph in list `num_id` at `level`.
    pub fn level(&self, num_id: &str, level: u8) -> Option<&Level> {
        let num = self.nums.get(num_id)?;
        if let Some((_, Some(replaced))) = num.override_of(level) {
            return Some(replaced);
        }
        let (_, a) = self.abstract_of(num)?;
        a.levels.get(usize::from(level))?.as_ref()
    }

    /// Count a paragraph in list `num_id` at `level` and return its label.
    pub fn next(&mut self, num_id: &str, level: u8) -> Option<Label> {
        // What the count needs of each level, copied out so the counters can
        // be updated while the definitions stay borrowed nowhere.
        let mut defs = [(1u32, Format::Decimal, None::<u32>); LEVELS];
        for (l, def) in (0u8..).zip(defs.iter_mut()) {
            if let Some(found) = self.level(num_id, l) {
                *def = (found.start, found.format, found.restart);
            }
        }
        let this = self.level(num_id, level)?;
        let (pattern, suffix, legal) = (this.text.clone(), this.suffix, this.legal);
        let num = self.nums.get(num_id)?;
        let start_override = num.override_of(level).and_then(|(s, _)| s);
        let abstract_id = self.abstract_of(num)?.0.to_string();

        let restart = match self.nums.get_mut(num_id) {
            Some(num) if start_override.is_some() && num.started & (1 << level) == 0 => {
                num.started |= 1 << level;
                true
            }
            _ => false,
        };
        let counters = &mut self.abstracts.get_mut(&abstract_id)?.counters;
        let own_start = defs.get(usize::from(level)).map_or(1, |d| d.0);
        let slot = counters.get_mut(usize::from(level))?;
        *slot = Some(match (*slot, restart) {
            (Some(n), false) => n.saturating_add(1),
            _ => start_override.unwrap_or(own_start),
        });
        // Deeper levels restart, unless their lvlRestart says otherwise.
        for (deeper, &(_, _, after)) in defs.iter().enumerate().skip(usize::from(level) + 1) {
            let restarts = match after {
                Some(0) => false,
                Some(after) => after as usize > usize::from(level),
                None => true,
            };
            if restarts {
                if let Some(c) = counters.get_mut(deeper) {
                    *c = None;
                }
            }
        }

        let mut text = String::new();
        let mut chars = pattern.chars().peekable();
        while let Some(ch) = chars.next() {
            let digit = chars.peek().and_then(|d| d.to_digit(10));
            match digit {
                Some(d @ 1..=9) if ch == '%' => {
                    chars.next();
                    let i = d as usize - 1;
                    let def = defs.get(i);
                    let n = counters
                        .get(i)
                        .copied()
                        .flatten()
                        .unwrap_or_else(|| def.map_or(1, |d| d.0));
                    // Legal numbering shows every level in Arabic numerals.
                    let format = match def.map(|d| d.1) {
                        Some(Format::None) => continue,
                        Some(Format::Bullet) | None => Format::Decimal,
                        _ if legal => Format::Decimal,
                        Some(f) => f,
                    };
                    text.push_str(&format_number(n, format));
                }
                _ => text.push(ch),
            }
        }
        Some(Label { text, suffix })
    }
}

/// A list number in the given format.
pub fn format_number(n: u32, format: Format) -> String {
    let model = match format {
        Format::None => return String::new(),
        Format::DecimalZero if n < 10 => return format!("0{n}"),
        Format::Decimal | Format::DecimalZero | Format::Bullet => NumberFormat::Decimal,
        Format::LowerLetter => NumberFormat::LowerLetter,
        Format::UpperLetter => NumberFormat::UpperLetter,
        Format::LowerRoman => NumberFormat::LowerRoman,
        Format::UpperRoman => NumberFormat::UpperRoman,
        Format::Ordinal => NumberFormat::Ordinal,
        Format::CardinalText => NumberFormat::CardinalText,
        Format::OrdinalText => NumberFormat::OrdinalText,
        Format::Hex => NumberFormat::Hex,
        Format::Chicago => NumberFormat::Chicago,
        Format::NumberInDash => NumberFormat::NumberInDash,
        Format::RussianLower => NumberFormat::RussianLower,
        Format::RussianUpper => NumberFormat::RussianUpper,
    };
    model.format(n)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::xml::parse;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    fn numbering(body: &str) -> Numbering {
        let root = parse(
            format!("<w:numbering {W}>{body}</w:numbering>").as_bytes(),
            "numbering",
        )
        .unwrap();
        Numbering::parse(&root, Vec::new())
    }

    const OUTLINE: &str = r#"<w:abstractNum w:abstractNumId="0">
      <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
      <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/></w:lvl>
      <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="%3."/><w:suff w:val="space"/></w:lvl>
    </w:abstractNum>
    <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#61623;"/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl></w:abstractNum>
    <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
    <w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>
    <w:num w:numId="3"><w:abstractNumId w:val="1"/></w:num>"#;

    fn labels(n: &mut Numbering, items: &[(&str, u8)]) -> Vec<String> {
        items
            .iter()
            .map(|&(id, level)| n.next(id, level).unwrap().text)
            .collect()
    }

    #[test]
    fn counts_levels_and_restarts_deeper_ones() {
        let mut n = numbering(OUTLINE);
        assert_eq!(
            labels(
                &mut n,
                &[("1", 0), ("1", 1), ("1", 1), ("1", 2), ("1", 0), ("1", 1)]
            ),
            ["1.", "1.a)", "1.b)", "i.", "2.", "2.a)"]
        );
        assert_eq!(n.next("1", 2).unwrap().suffix, Suffix::Space);
        assert_eq!(n.level("1", 0).unwrap().para.indent_left, Some(36.0));
    }

    #[test]
    fn shares_counters_across_nums_until_a_start_override() {
        let mut n = numbering(OUTLINE);
        assert_eq!(
            labels(&mut n, &[("1", 0), ("1", 0), ("2", 0), ("2", 0), ("1", 0)]),
            ["1.", "2.", "5.", "6.", "7."]
        );
    }

    #[test]
    fn keeps_bullet_text_as_written() {
        let mut n = numbering(OUTLINE);
        assert_eq!(n.next("3", 0).unwrap().text, "\u{F0B7}");
        assert!(n.next("9", 0).is_none());
    }

    #[test]
    fn reads_the_formats_the_fonts_can_show() {
        let level = |format: &str| {
            let body = format!(
                r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="2"/><w:numFmt w:val="{format}"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
            );
            let mut n = numbering(&body);
            let label = n.next("1", 0).unwrap().text;
            let unsupported = n
                .abstracts
                .values()
                .any(|a| a.levels.iter().flatten().any(|l| l.unsupported));
            (label, unsupported)
        };
        assert_eq!(level("ordinalText"), ("Second.".to_owned(), false));
        assert_eq!(level("russianUpper"), ("Б.".to_owned(), false));
        assert_eq!(level("chicago"), ("\u{2020}.".to_owned(), false));
        assert_eq!(level("decimalHalfWidth"), ("2.".to_owned(), false));
        // Digits the fonts can't enclose stay decimal, and are reported.
        assert_eq!(level("decimalEnclosedCircle"), ("2.".to_owned(), true));
    }

    #[test]
    fn formats_numbers_like_word() {
        assert_eq!(format_number(28, Format::LowerLetter), "bb");
        assert_eq!(format_number(1994, Format::UpperRoman), "MCMXCIV");
        assert_eq!(format_number(7, Format::DecimalZero), "07");
        assert_eq!(format_number(0, Format::UpperLetter), "");
        assert_eq!(format_number(1, Format::Ordinal), "1st");
        assert_eq!(format_number(12, Format::Ordinal), "12th");
        assert_eq!(format_number(23, Format::Ordinal), "23rd");
        assert_eq!(format_number(111, Format::Ordinal), "111th");
        assert_eq!(format_number(21, Format::CardinalText), "Twenty-one");
        assert_eq!(
            format_number(1101, Format::CardinalText),
            "One thousand one hundred one"
        );
        assert_eq!(format_number(12, Format::OrdinalText), "Twelfth");
        assert_eq!(format_number(40, Format::OrdinalText), "Fortieth");
        assert_eq!(format_number(103, Format::OrdinalText), "One hundred third");
        assert_eq!(format_number(255, Format::Hex), "FF");
        assert_eq!(format_number(6, Format::Chicago), "\u{2020}\u{2020}");
        assert_eq!(format_number(3, Format::NumberInDash), "- 3 -");
        assert_eq!(format_number(10, Format::RussianLower), "к");
        assert_eq!(format_number(30, Format::RussianLower), "аа");
        assert_eq!(format_number(31, Format::RussianUpper), "Аб");
    }
}
