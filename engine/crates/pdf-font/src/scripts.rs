//! The bundled fonts for text that needs shaping: one Noto Sans file per
//! script and weight (`web/src/platform/fonts/<script>-<style>.woff`, cut by
//! `scripts/cut-fonts.py`, whose `SCRIPTS` lists the same blocks), with
//! Liberation Sans for the rest of the text.

const DANDA: (u32, u32) = (0x0964, 0x0965);

/// The stress and Vedic marks that Indic scripts share, though Unicode puts
/// them in Devanagari's blocks: a mark goes with the letter it sits on.
pub fn shared_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0951..=0x0954 | 0x1CD0..=0x1CFF)
}

/// Script → its Unicode blocks. A character belongs to the first script
/// whose blocks hold it.
pub const SCRIPTS: &[(&str, &[(u32, u32)])] = &[
    (
        "devanagari",
        &[(0x0900, 0x097F), (0xA8E0, 0xA8FF), (0x1CD0, 0x1CFF)],
    ),
    ("bengali", &[(0x0980, 0x09FF)]),
    ("gurmukhi", &[(0x0A00, 0x0A7F)]),
    ("gujarati", &[(0x0A80, 0x0AFF)]),
    ("oriya", &[(0x0B00, 0x0B7F)]),
    ("tamil", &[(0x0B80, 0x0BFF)]),
    ("telugu", &[(0x0C00, 0x0C7F)]),
    ("kannada", &[(0x0C80, 0x0CFF)]),
    ("malayalam", &[(0x0D00, 0x0D7F)]),
    ("sinhala", &[(0x0D80, 0x0DFF)]),
    ("thai", &[(0x0E00, 0x0E7F)]),
    ("lao", &[(0x0E80, 0x0EFF)]),
    (
        "myanmar",
        &[(0x1000, 0x109F), (0xA9E0, 0xA9FF), (0xAA60, 0xAA7F)],
    ),
    ("khmer", &[(0x1780, 0x17FF), (0x19E0, 0x19FF)]),
    ("hebrew", &[(0x0590, 0x05FF), (0xFB1D, 0xFB4F)]),
    (
        "arabic",
        &[
            (0x0600, 0x06FF),
            (0x0750, 0x077F),
            (0x08A0, 0x08FF),
            (0xFB50, 0xFDFF),
            (0xFE70, 0xFEFF),
        ],
    ),
];

/// The script a character needs a script font for, if any. The dandas,
/// shared by the Indic scripts, have none: they take the font of the text
/// beside them.
pub fn script(c: char) -> Option<&'static str> {
    let c = u32::from(c);
    if (DANDA.0..=DANDA.1).contains(&c) || shared_mark(char::from_u32(c)?) {
        return None;
    }
    SCRIPTS
        .iter()
        .find(|(_, blocks)| {
            blocks
                .iter()
                .any(|&(start, end)| (start..=end).contains(&c))
        })
        .map(|&(name, _)| name)
}

/// Whether `text` needs the shape engine: it has a character of a script
/// in [`SCRIPTS`].
pub fn needs_shaping(text: &str) -> bool {
    text.chars().any(|c| script(c).is_some())
}

/// The font files for shaping `text`, by file name without `.woff`: the
/// scripts' fonts in order of first use, then Liberation Sans when any other
/// character (not a space) is present. The shape engine takes
/// each character from the first file that has it, keeping digits and
/// punctuation in the font of the text beside them.
pub fn fonts_for(text: &str, bold: bool) -> Vec<String> {
    let style = if bold { "bold" } else { "regular" };
    let mut names: Vec<String> = Vec::new();
    let mut latin = false;
    for c in text.chars() {
        match script(c) {
            Some(name) => {
                let file = format!("{name}-{style}");
                if !names.contains(&file) {
                    names.push(file);
                }
            }
            // Every script font has the space and the no-break space; for
            // anything else, Liberation Sans is listed in case the script
            // font lacks it (the shape engine reports which it drew from).
            None => latin |= !matches!(c, ' ' | '\u{a0}') && !c.is_control(),
        }
    }
    if latin || names.is_empty() {
        names.push(format!("liberation-sans-{style}-ext"));
    }
    names
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::test_util::font;

    #[test]
    fn picks_script_fonts_then_the_latin_fallback() {
        assert_eq!(
            fonts_for("पृष्ठ 3", false),
            ["devanagari-regular", "liberation-sans-regular-ext"]
        );
        assert_eq!(fonts_for("מסמך סודי", true), ["hebrew-bold"]);
        assert_eq!(
            fonts_for("Page பக்கம் صفحة", false),
            [
                "tamil-regular",
                "arabic-regular",
                "liberation-sans-regular-ext"
            ]
        );
        assert!(needs_shaping("ร่าง"));
        assert_eq!(
            fonts_for("গোপনীয়।", true),
            ["bengali-bold", "liberation-sans-bold-ext"]
        );
        assert_eq!(fonts_for("गोपनीय मसौदा", true), ["devanagari-bold"]);
        // A shared Indic mark belongs to no script: it follows its letter.
        assert_eq!(script('\u{951}'), None);
        assert_eq!(
            fonts_for("ক\u{951}", false),
            ["bengali-regular", "liberation-sans-regular-ext"]
        );
        assert!(!needs_shaping("Страница 3"));
    }

    #[test]
    fn every_script_font_covers_its_letters() {
        // A letter from each script, and the bold file too.
        let samples = [
            ("devanagari", 'क'),
            ("bengali", 'ক'),
            ("gurmukhi", 'ਕ'),
            ("gujarati", 'ક'),
            ("oriya", 'କ'),
            ("tamil", 'க'),
            ("telugu", 'క'),
            ("kannada", 'ಕ'),
            ("malayalam", 'ക'),
            ("sinhala", 'ක'),
            ("thai", 'ก'),
            ("lao", 'ກ'),
            ("myanmar", 'က'),
            ("khmer", 'ក'),
            ("hebrew", 'א'),
            ("arabic", 'ب'),
        ];
        assert_eq!(samples.len(), SCRIPTS.len());
        for (name, letter) in samples {
            assert_eq!(script(letter), Some(name));
            for style in ["regular", "bold"] {
                let f = font(&format!("{name}-{style}"));
                assert!(f.glyph(letter).is_some(), "{name}-{style}");
                assert!(
                    f.table(b"GSUB").is_some(),
                    "{name}-{style} keeps its layout tables"
                );
            }
        }
    }
}
