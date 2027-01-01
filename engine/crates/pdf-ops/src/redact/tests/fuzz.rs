//! Redaction of content mixed with random operators: whatever a page
//! shows, poppler reads none of a secret drawn under an area once it's
//! redacted. `REDACT_FUZZ_CASES` sets how many pages are tried.

use super::*;
use crate::test_util::word_boxes;

/// The word to hide, in pieces that can't be read from other text.
const WORD: &str = "SECRETWORD";

/// Content around `WORD`, as viewers show text in different ways.
const SEEDS: &[&str] = &[
    "BT /F1 10 Tf 20 100 Td (Public SECRETWORD Public) Tj ET",
    "BT /F1 10 Tf 2 Tc 3 Tw 20 100 Td [(Pub) -200 (SECRETWORD) 120 (lic)] TJ ET",
    "BT /F1 12 Tf 14 TL 20 150 Td (Public) Tj (SECRETWORD) ' 1 2 (Public) \" ET",
    "q 1 0 0 1 10 20 cm /Fm1 Do Q BT /F1 10 Tf 20 20 Td (Public) Tj ET",
    "BT /F1 10 Tf 150 Tz 4 Ts 20 100 Td <534543524554574f5244> Tj ET",
    // Readers take the replacement text, not the glyphs, as what's shown.
    "/Span << /ActualText (SECRETWORD) >> BDC BT /F1 10 Tf 0 1 -1 0 120 40 Tm (Public) Tj ET EMC",
];

/// Operators and operands mixed into the content.
const NOISE: &[&str] = &[
    "q",
    "Q",
    "1 0 0 1 5 7 cm",
    "0.5 0 0 2 10 -20 cm",
    "0 1 -1 0 150 0 cm",
    "/F1 14 Tf",
    "3 Tc",
    "5 Tw",
    "50 Tz",
    "2 Ts",
    "12 TL",
    "T*",
    "7 -3 Td",
    "1 0 0 1 30 40 Tm",
    "BT",
    "ET",
    "3 Tr",
    "7 Tr",
    "BI /W 1 /H 1 /BPC 8 /CS /G ID \u{0} EI",
    "10 10 m 50 50 l S",
    "0 0 50 50 re f",
    "0 0 80 80 re W n",
    "[(x) 50 (y)] TJ",
    "(abc) Tj",
    "(SECRETWORD) '",
    "/P << /MCID 0 >> BDC",
    "EMC",
    "(a\\)b) Tj",
    "%note\n",
    "123.5",
    "-7",
    "/Fm1 Do",
];

/// A form drawing `WORD`, for the seeds naming `/Fm1`.
fn form() -> String {
    let data = "BT /F1 10 Tf 30 60 Td (SECRETWORD) Tj ET";
    format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }
}

/// Seed content with noise put in, and tokens taken out, at random.
fn content(rng: &mut Rng) -> String {
    let seed = SEEDS[rng.below(SEEDS.len())];
    let mut tokens: Vec<String> = seed.split(' ').map(str::to_string).collect();
    for _ in 0..rng.below(8) {
        let at = rng.below(tokens.len() + 1);
        if rng.below(5) == 0 && at < tokens.len() {
            tokens.remove(at);
        } else {
            tokens.insert(at, NOISE[rng.below(NOISE.len())].to_string());
        }
    }
    tokens.join(" ")
}

/// Whether text shows any four letters of `WORD` in a row.
fn shows_word(text: &str) -> bool {
    let text = text.to_uppercase();
    (0..=WORD.len() - 4).any(|i| text.contains(&WORD[i..i + 4]))
}

#[test]
fn hides_a_word_under_its_areas_among_random_operators() {
    let cases: u64 = std::env::var("REDACT_FUZZ_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(150);
    let png = fixture("rgb.png");
    let mut tried = 0;
    for case in 0..cases {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (case + 1).wrapping_mul(0xA24B_AED4_963E_E407));
        let content = content(&mut rng);
        let page = |content: &str| page_with(content, "/XObject << /Fm1 6 0 R >>", "", &[&form()]);
        let pdf = page(&content);
        let Some(mut before) = word_boxes(&pdf, 1) else {
            return;
        };
        // Replacement text hides the glyphs it stands for from readers:
        // read them too, as a person sees them.
        before.extend(word_boxes(&page(&content.replace("/ActualText", "/Unread")), 1).unwrap());
        // Areas over every word the secret shows in.
        let areas: Vec<Area> = before
            .iter()
            .filter(|(text, _)| shows_word(text))
            .map(|(_, [x0, y0, x1, y1])| area(x0 - 1.0, y0 - 1.0, x1 - x0 + 2.0, y1 - y0 + 2.0))
            .filter(|a| a.rect[2] > 0.0 && a.rect[3] > 0.0)
            .collect();
        if areas.is_empty() {
            continue;
        }
        tried += 1;
        let f = files(pdf);
        let flatten = pages_to_flatten(&f, &areas).unwrap();
        let pictures: Vec<(usize, Image<'_>)> =
            flatten.iter().map(|&p| (p, Image::Encoded(&png))).collect();
        let out = redact(
            &f,
            &Redaction {
                pictures: &pictures,
                ..plain(&areas)
            },
        )
        .unwrap_or_else(|e| panic!("case {case}: {e:?}\n{content}"));
        let after = word_boxes(&out, 1).unwrap();
        let left: Vec<&str> = after
            .iter()
            .map(|(text, _)| text.as_str())
            .filter(|text| shows_word(text))
            .collect();
        assert!(left.is_empty(), "case {case}: {left:?} left\n{content}");
    }
    assert!(
        tried > cases / 4,
        "only {tried} of {cases} pages show the word"
    );
}
