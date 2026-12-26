//! Footnote and endnote numbering (`w:footnotePr`, `w:endnotePr`).

use crate::xml::{Element, Ns};
use typeset::model::NumberFormat;

/// How a kind of note is numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteNumbering {
    format: NumberFormat,
    start: u32,
    /// Numbering starts again in each section.
    pub each_section: bool,
}

impl Default for NoteNumbering {
    fn default() -> Self {
        NoteNumbering::new(false)
    }
}

impl NoteNumbering {
    /// Word's defaults: footnotes 1, 2, 3; endnotes i, ii, iii.
    pub fn new(endnote: bool) -> NoteNumbering {
        NoteNumbering {
            format: if endnote {
                NumberFormat::LowerRoman
            } else {
                NumberFormat::Decimal
            },
            start: 1,
            each_section: false,
        }
    }

    /// These defaults as changed by a `w:footnotePr` or `w:endnotePr`.
    /// Restarting on each page is taken as continuous.
    pub fn parse(mut self, pr: &Element) -> NoteNumbering {
        let val = |name| pr.child(Ns::W, name).and_then(Element::val);
        if let Some(format) = val("numFmt") {
            self.format = match format {
                "chicago" => NumberFormat::Chicago,
                "lowerRoman" => NumberFormat::LowerRoman,
                "upperRoman" => NumberFormat::UpperRoman,
                "lowerLetter" => NumberFormat::LowerLetter,
                "upperLetter" => NumberFormat::UpperLetter,
                "ordinal" => NumberFormat::Ordinal,
                "cardinalText" => NumberFormat::CardinalText,
                "ordinalText" => NumberFormat::OrdinalText,
                "hex" => NumberFormat::Hex,
                "numberInDash" => NumberFormat::NumberInDash,
                "russianLower" => NumberFormat::RussianLower,
                "russianUpper" => NumberFormat::RussianUpper,
                _ => NumberFormat::Decimal,
            };
        }
        if let Some(start) = val("numStart").and_then(|v| v.trim().parse().ok()) {
            self.start = start;
        }
        if let Some(restart) = val("numRestart") {
            self.each_section = restart == "eachSect";
        }
        self
    }

    /// The mark of the `n`th note, counting from 1.
    pub fn mark(self, n: u32) -> String {
        self.format.format((self.start + n).saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::xml::parse;

    #[test]
    fn numbers_like_word() {
        let pr = parse(
            br#"<w:footnotePr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:numFmt w:val="upperLetter"/><w:numStart w:val="3"/><w:numRestart w:val="eachSect"/></w:footnotePr>"#,
            "settings",
        )
        .unwrap();
        let custom = NoteNumbering::new(false).parse(&pr);
        assert_eq!((custom.mark(1), custom.each_section), ("C".into(), true));
        assert_eq!(NoteNumbering::new(true).mark(4), "iv");
        let chicago = NoteNumbering {
            format: NumberFormat::Chicago,
            ..NoteNumbering::new(false)
        };
        assert_eq!(
            [chicago.mark(2), chicago.mark(5)],
            ["\u{2020}".to_string(), "**".into()]
        );
    }
}
