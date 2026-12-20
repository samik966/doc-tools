//! The bundled fonts: which face a run uses, and reading and subsetting them.
//!
//! Word's fonts are replaced by open fonts with the same advance widths and
//! vertical metrics, so lines and pages break where Word breaks them.

mod sfnt;
mod subset;

pub use sfnt::Font;

/// A bundled family, metric-compatible with a common Word font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    /// Calibri.
    Carlito,
    /// Cambria.
    Caladea,
    /// Arial, Helvetica.
    LiberationSans,
    /// Times New Roman.
    LiberationSerif,
    /// Courier New.
    LiberationMono,
}

impl Family {
    fn slug(self) -> &'static str {
        match self {
            Family::Carlito => "carlito",
            Family::Caladea => "caladea",
            Family::LiberationSans => "liberation-sans",
            Family::LiberationSerif => "liberation-serif",
            Family::LiberationMono => "liberation-mono",
        }
    }

    /// The family's name as shown to the user.
    pub fn display_name(self) -> &'static str {
        match self {
            Family::Carlito => "Carlito",
            Family::Caladea => "Caladea",
            Family::LiberationSans => "Liberation Sans",
            Family::LiberationSerif => "Liberation Serif",
            Family::LiberationMono => "Liberation Mono",
        }
    }

    /// The name in the bundled files: Carlito and Liberation reserve theirs
    /// under the OFL, so `scripts/cut-fonts.py` renames the cut files.
    fn postscript(self) -> &'static str {
        match self {
            Family::Carlito => "DTSans",
            Family::Caladea => "Caladea",
            Family::LiberationSans => "DTGrotesk",
            Family::LiberationSerif => "DTRoman",
            Family::LiberationMono => "DTMono",
        }
    }

    /// Caladea has no Greek or Cyrillic: such text falls back to Liberation Serif.
    fn has_extended(self) -> bool {
        self != Family::Caladea
    }

    /// Whether every face of the family's Latin file draws `ch` (a basic
    /// character). Only Caladea has gaps worth a fallback, among them the
    /// round list bullets and, in italic, Romanian ș ț.
    fn covers(self, ch: char) -> bool {
        self != Family::Caladea || caladea_covers(ch)
    }

    pub(crate) fn serif(self) -> bool {
        matches!(self, Family::Caladea | Family::LiberationSerif)
    }

    pub(crate) fn fixed_pitch(self) -> bool {
        self == Family::LiberationMono
    }
}

/// One face of a bundled family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FaceId {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl FaceId {
    /// The font file's name without the extension, e.g. `carlito-bold-italic`.
    /// The `-ext` file of the same face adds Greek, Cyrillic and Vietnamese.
    pub fn file_name(self, extended: bool) -> String {
        let style = match (self.bold, self.italic) {
            (false, false) => "regular",
            (true, false) => "bold",
            (false, true) => "italic",
            (true, true) => "bold-italic",
        };
        let ext = if extended { "-ext" } else { "" };
        format!("{}-{style}{ext}", self.family.slug())
    }

    /// PostScript name, e.g. `DTSans-BoldItalic`.
    pub(crate) fn postscript_name(self) -> String {
        let style = match (self.bold, self.italic) {
            (false, false) => "Regular",
            (true, false) => "Bold",
            (false, true) => "Italic",
            (true, true) => "BoldItalic",
        };
        format!("{}-{style}", self.family.postscript())
    }

    /// Where characters this face lacks are looked up.
    fn fallback(self) -> FaceId {
        FaceId {
            family: Family::LiberationSerif,
            ..self
        }
    }

    /// The face and file that draw `ch`: this face's own, or Liberation
    /// Serif's for characters Caladea lacks. `true` for the extended file.
    pub(crate) fn file_for(self, ch: char) -> (FaceId, bool) {
        let basic = is_basic(ch);
        let own = if basic {
            self.family.covers(ch)
        } else {
            self.family.has_extended()
        };
        (if own { self } else { self.fallback() }, !basic)
    }
}

/// Whether `ch` is in the ranges the Latin files are cut for (not that every
/// face draws it). Must match `BASIC` in `scripts/cut-fonts.py`.
pub fn is_basic(ch: char) -> bool {
    matches!(ch as u32,
        0x0020..=0x007E | 0x00A0..=0x024F | 0x02B0..=0x036F | 0x2000..=0x206F
        | 0x20A0..=0x20CF | 0x2100..=0x214F | 0x2190..=0x2199
        | 0x2212 | 0x221E | 0x2248 | 0x2260 | 0x2264..=0x2265
        | 0x25A0 | 0x25AA..=0x25AB | 0x25CB | 0x25CF | 0x25E6 | 0xFB00..=0xFB06)
}

/// Basic characters all four Caladea faces draw (measured from the files).
fn caladea_covers(ch: char) -> bool {
    matches!(ch as u32,
        0x0020..=0x007E | 0x00A0..=0x013B | 0x013D..=0x0148 | 0x014A..=0x0161 | 0x0164..=0x017F
        | 0x0192 | 0x01FA..=0x01FF | 0x021A | 0x0237 | 0x02C6..=0x02C7 | 0x02C9 | 0x02D8..=0x02DD
        | 0x0300..=0x0304 | 0x0306..=0x0308 | 0x030A..=0x030C | 0x0327..=0x0328 | 0x2013..=0x2015
        | 0x2017..=0x201E | 0x2020..=0x2022 | 0x2026 | 0x2030 | 0x2032..=0x2033 | 0x2039..=0x203A
        | 0x203C | 0x203E | 0x2044 | 0x20A3..=0x20A4 | 0x20A7 | 0x20AC | 0x2105 | 0x2113 | 0x2116
        | 0x2122 | 0x2126 | 0x212E | 0x2190..=0x2195 | 0x2212 | 0x221E | 0x2248 | 0x2260
        | 0x2264..=0x2265 | 0xFB01..=0xFB02)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::test_util::font;

    const FAMILIES: [Family; 5] = [
        Family::Carlito,
        Family::Caladea,
        Family::LiberationSans,
        Family::LiberationSerif,
        Family::LiberationMono,
    ];

    fn faces() -> impl Iterator<Item = FaceId> {
        FAMILIES.into_iter().flat_map(|family| {
            [(false, false), (true, false), (false, true), (true, true)].map(|(bold, italic)| {
                FaceId {
                    family,
                    bold,
                    italic,
                }
            })
        })
    }

    #[test]
    fn basic_files_draw_common_text() {
        let sample = "AZaz09!~¡ÿĀž ˆ˜ –—‘’“”…‰€£ ™№ ←↓ −∞≈≠≤≥ ﬁﬂ •";
        for face in faces() {
            let file = font(face, false);
            for ch in sample.chars().filter(|c| *c != ' ') {
                assert!(is_basic(ch), "{ch:?} is not basic");
                assert!(
                    file.glyph(ch).is_some(),
                    "{} lacks {ch:?}",
                    face.file_name(false)
                );
            }
        }
    }

    #[test]
    fn caladea_routes_only_what_it_draws_to_itself() {
        for face in faces().filter(|f| f.family == Family::Caladea) {
            let own = font(face, false);
            let fallback = font(face.fallback(), false);
            for ch in (0x20..0xFFFF)
                .filter_map(char::from_u32)
                .filter(|&c| is_basic(c))
            {
                match face.file_for(ch) {
                    (f, false) if f == face => {
                        assert!(own.glyph(ch).is_some(), "Caladea lacks {ch:?}")
                    }
                    (f, false) => {
                        assert_eq!(f, face.fallback());
                        assert!(
                            own.glyph(ch).is_none() || fallback.glyph(ch).is_some(),
                            "{ch:?} routed away needlessly"
                        );
                    }
                    other => panic!("{ch:?} routed to {other:?}"),
                }
            }
        }
    }

    #[test]
    fn extended_files_cover_greek_and_cyrillic() {
        for face in faces().filter(|f| f.family.has_extended()) {
            let file = font(face, true);
            for ch in "αΩжЯẞ".chars() {
                assert!(
                    file.glyph(ch).is_some(),
                    "{} lacks {ch:?}",
                    face.file_name(true)
                );
            }
        }
    }

    #[test]
    fn caladea_falls_back_to_liberation_serif_for_greek() {
        let caladea = FaceId {
            family: Family::Caladea,
            bold: true,
            italic: false,
        };
        let (face, extended) = caladea.file_for('λ');
        assert_eq!(face.file_name(extended), "liberation-serif-bold-ext");
        assert_eq!(caladea.file_for('a'), (caladea, false));
        let (face, extended) = caladea.file_for('●');
        assert_eq!(face.file_name(extended), "liberation-serif-bold");
    }
}
