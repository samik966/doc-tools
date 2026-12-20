//! Which bundled family stands in for a Word font. Metric-compatible
//! replacements keep line breaks; other fonts get the family closest in
//! kind (serif, sans or monospaced), and are reported as substituted.

use crate::styles::FontRef;
use crate::xml::{Element, Ns};
use std::collections::HashMap;
use typeset::font::Family;

/// The theme's heading and body fonts (`a:majorFont`, `a:minorFont`).
#[derive(Debug, Clone, Default)]
pub struct Theme {
    pub major: Option<String>,
    pub minor: Option<String>,
}

impl Theme {
    pub fn parse(root: &Element) -> Theme {
        let scheme = root
            .child(Ns::A, "themeElements")
            .and_then(|t| t.child(Ns::A, "fontScheme"));
        let latin = |kind| {
            scheme
                .and_then(|s| s.child(Ns::A, kind))
                .and_then(|f| f.child(Ns::A, "latin"))
                .and_then(|l| l.attr(Ns::None, "typeface"))
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        };
        Theme {
            major: latin("majorFont"),
            minor: latin("minorFont"),
        }
    }
}

/// Kind of a font, from the font table (`w:family`, `w:pitch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Serif,
    Sans,
    Mono,
}

/// The font table: classes of the fonts a document names.
#[derive(Debug, Clone, Default)]
pub struct FontTable(HashMap<String, Class>);

impl FontTable {
    pub fn parse(root: &Element) -> FontTable {
        let mut classes = HashMap::new();
        for font in root.children_named(Ns::W, "font") {
            let Some(name) = font.attr(Ns::W, "name") else {
                continue;
            };
            let fixed = font.child(Ns::W, "pitch").and_then(Element::val) == Some("fixed");
            let class = match font.child(Ns::W, "family").and_then(Element::val) {
                _ if fixed => Class::Mono,
                Some("modern") => Class::Mono,
                Some("roman") => Class::Serif,
                _ => Class::Sans,
            };
            classes.insert(name.to_ascii_lowercase(), class);
        }
        FontTable(classes)
    }
}

/// The bundled family for a font name, and whether it keeps Word's line
/// breaks (same advance widths).
pub fn family_for(name: &str, table: &FontTable) -> (Family, bool) {
    let lower = name.trim().to_ascii_lowercase();
    let exact = match lower.as_str() {
        "calibri" | "carlito" => Some(Family::Carlito),
        "cambria" | "cambria math" | "caladea" => Some(Family::Caladea),
        "arial" | "helvetica" | "liberation sans" | "arimo" => Some(Family::LiberationSans),
        "times new roman" | "times" | "liberation serif" | "tinos" => Some(Family::LiberationSerif),
        "courier new" | "courier" | "liberation mono" | "cousine" => Some(Family::LiberationMono),
        _ => None,
    };
    if let Some(family) = exact {
        return (family, true);
    }
    let family = if lower.starts_with("calibri") {
        Family::Carlito
    } else if lower.starts_with("cambria") {
        Family::Caladea
    } else {
        match table.0.get(&lower) {
            Some(Class::Mono) => Family::LiberationMono,
            Some(Class::Serif) => Family::LiberationSerif,
            Some(Class::Sans) => Family::LiberationSans,
            None if ["mono", "consol", "courier", "code"]
                .iter()
                .any(|k| lower.contains(k)) =>
            {
                Family::LiberationMono
            }
            None if [
                "georgia",
                "garamond",
                "book antiqua",
                "palatino",
                "century",
                "baskerville",
                "bookman",
                "serif",
            ]
            .iter()
            .any(|k| lower.contains(k))
                && !lower.contains("sans") =>
            {
                Family::LiberationSerif
            }
            None => Family::LiberationSans,
        }
    };
    (family, false)
}

/// Resolves a run's font reference to a name, through the theme.
pub fn font_name<'a>(font: Option<&'a FontRef>, theme: &'a Theme) -> &'a str {
    match font {
        Some(FontRef::Named(name)) => name,
        Some(FontRef::Major) => theme.major.as_deref().unwrap_or("Calibri Light"),
        Some(FontRef::Minor) => theme.minor.as_deref().unwrap_or("Calibri"),
        // ECMA-376's default when nothing names a font.
        None => "Times New Roman",
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::xml::parse;

    #[test]
    fn maps_word_fonts_to_metric_compatible_families() {
        let table = FontTable::default();
        assert_eq!(family_for("Calibri", &table), (Family::Carlito, true));
        assert_eq!(
            family_for("Times New Roman", &table),
            (Family::LiberationSerif, true)
        );
        assert_eq!(
            family_for("Calibri Light", &table),
            (Family::Carlito, false)
        );
        assert_eq!(family_for("Aptos", &table), (Family::LiberationSans, false));
        assert_eq!(
            family_for("Consolas", &table),
            (Family::LiberationMono, false)
        );
        assert_eq!(
            family_for("Georgia", &table),
            (Family::LiberationSerif, false)
        );
    }

    #[test]
    fn uses_the_font_table_for_other_fonts() {
        let xml = br#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:font w:name="Fancy Serif"><w:family w:val="roman"/><w:pitch w:val="variable"/></w:font>
          <w:font w:name="Terminal Pro"><w:family w:val="swiss"/><w:pitch w:val="fixed"/></w:font></w:fonts>"#;
        let table = FontTable::parse(&parse(xml, "fontTable").unwrap());
        assert_eq!(
            family_for("fancy serif", &table),
            (Family::LiberationSerif, false)
        );
        assert_eq!(
            family_for("Terminal Pro", &table),
            (Family::LiberationMono, false)
        );
    }

    #[test]
    fn reads_theme_fonts() {
        let xml = br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Office">
          <a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont>
          </a:fontScheme></a:themeElements></a:theme>"#;
        let theme = Theme::parse(&parse(xml, "theme").unwrap());
        assert_eq!(font_name(Some(&FontRef::Minor), &theme), "Calibri");
        assert_eq!(font_name(Some(&FontRef::Major), &theme), "Calibri Light");
    }
}
