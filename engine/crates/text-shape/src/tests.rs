#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;

fn font(name: &str) -> Vec<u8> {
    if name == "cjk-sample" {
        let path = format!("{}/fixtures/cjk-sample.woff", env!("CARGO_MANIFEST_DIR"));
        return std::fs::read(path).unwrap();
    }
    let path = format!(
        "{}/../../../web/src/platform/fonts/{name}.woff",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap()
}

/// The glyph ids of each line, shaped with a language.
fn ids(names: &[&str], texts: &[&str], language: Option<&str>) -> Vec<Vec<u16>> {
    let files: Vec<Vec<u8>> = names.iter().map(|n| font(n)).collect();
    let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let (lines, _) = shape(&refs, texts, language).unwrap();
    lines
        .lines
        .iter()
        .map(|l| l.glyphs.iter().map(|g| g.id).collect())
        .collect()
}

fn run(names: &[&str], texts: &[&str]) -> Result<Lines, Error> {
    let files: Vec<Vec<u8>> = names.iter().map(|n| font(n)).collect();
    let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    shape(&refs, texts, None).map(|(lines, _)| lines)
}

/// The text each glyph of `line` stands for, left to right.
fn texts<'a>(lines: &'a Lines, line: &Line) -> Vec<&'a str> {
    line.glyphs
        .iter()
        .map(|g| {
            lines
                .text
                .iter()
                .find(|(f, id, _)| *f == g.font && *id == g.id)
                .map_or("", |(_, _, t)| t.as_str())
        })
        .collect()
}

#[test]
fn forms_conjuncts_and_keeps_digits_in_the_script_font() {
    let lines = run(
        &["devanagari-regular", "liberation-sans-regular-ext"],
        &["पृष्ठ 3"],
    )
    .unwrap();
    let line = &lines.lines[0];
    // ष्ठ is one conjunct glyph: fewer glyphs than characters.
    assert!(line.glyphs.len() < "पृष्ठ 3".chars().count());
    assert!(
        line.glyphs.iter().all(|g| g.font == 0),
        "the digit stays in the Devanagari font"
    );
    // Liberation Sans, listed but not drawn from, isn't reported as used.
    let files = [
        font("devanagari-regular"),
        font("liberation-sans-regular-ext"),
    ];
    let (_, used) = shape(&[&files[0], &files[1]], &["पृष्ठ 3"], None).unwrap();
    assert_eq!(used, [0]);
    let (mixed, used) = shape(&[&files[0], &files[1]], &["Page पृष्ठ"], None).unwrap();
    assert_eq!(used, [0, 1]);
    assert_eq!(mixed.lines[0].glyphs[0].font, 1);
    assert!(line.width > 1.0);
    assert!(line.glyphs.windows(2).all(|w| w[0].x <= w[1].x + 0.5));
    assert_eq!(texts(&lines, line).concat(), "पृष्ठ 3");
}

#[test]
fn lays_out_right_to_left_text_with_numbers_left_to_right() {
    let lines = run(&["arabic-regular"], &["صفحة 12 من 30"]).unwrap();
    let line = &lines.lines[0];
    let shown = texts(&lines, line);
    // Displayed as "30 من 12 صفحة": the digits keep their order.
    assert_eq!(&shown[..2], ["3", "0"]);
    assert_eq!(shown.last(), Some(&"ص"));
    let twelve = shown.iter().position(|t| *t == "1").unwrap();
    assert_eq!(shown[twelve + 1], "2");
}

#[test]
fn embeds_right_to_left_words_in_latin_text() {
    let lines = run(
        &["hebrew-regular", "liberation-sans-regular-ext"],
        &["Page 3 עמוד"],
    )
    .unwrap();
    let line = &lines.lines[0];
    let shown = texts(&lines, line);
    assert_eq!(&shown[..4], ["P", "a", "g", "e"]);
    // The Hebrew word reads right to left: its last letter comes first.
    assert_eq!(shown.last(), Some(&"ע"));
    assert_eq!(line.glyphs[0].font, 1);
    assert_eq!(line.glyphs.last().unwrap().font, 0);
}

#[test]
fn shapes_thai_marks_and_bengali_and_tamil() {
    // Whether each character is named: in conjuncts drawn with several
    // unnamed glyphs, `ActualText` alone carries the text.
    for (name, text, exact) in [
        ("thai-regular", "น้ำ", true),
        ("thai-bold", "ฉบับร่าง", true),
        ("thai-bold", "สำเนา", true),
        ("bengali-regular", "গোপনীয়।", true),
        ("devanagari-regular", "पक्कि", false),
        ("devanagari-regular", "मम्मि", false),
        ("devanagari-regular", "क्ष क्षि", true),
        ("devanagari-regular", "शक्ति स्थिति", false),
        ("bengali-regular", "ক্ষ ক্তি", false),
        ("bengali-bold", "পৃষ্ঠা", true),
        ("tamil-regular", "பக்கம்", true),
    ] {
        let lines = run(&[name], &[text]).unwrap();
        let line = &lines.lines[0];
        assert!(!line.glyphs.is_empty() && line.width > 0.0, "{name}");
        assert!(
            line.glyphs.iter().all(|g| g.id != 0),
            "{name}: no missing glyphs"
        );
        // The per-glyph text holds only the text's characters, two-part
        // vowels split, each at most as often as the text does.
        let shown = texts(&lines, line).concat();
        let mut pool: Vec<char> = split_vowels(text).chars().collect();
        for c in shown.chars() {
            let at = pool.iter().position(|&p| p == c);
            assert!(at.is_some(), "{name} {text}: extra {c:?} in {shown}");
            if let Some(at) = at {
                pool.remove(at);
            }
        }
        assert_eq!(pool.is_empty(), exact, "{name} {text}: unnamed {pool:?}");
    }
}

#[test]
fn maps_a_glyph_to_its_own_character_in_every_cluster() {
    // গো is shaped as the glyphs of ে, গ and া: the ে glyph must still read
    // as ে in কে.
    let lines = run(&["bengali-bold"], &["গোপনীয় কে"]).unwrap();
    let line = &lines.lines[0];
    let shown = texts(&lines, line);
    // The vowel sign's glyph is the same in both words, and reads as ে.
    let e = shown.iter().position(|t| *t == "ে").unwrap();
    let id = line.glyphs[e].id;
    assert_eq!(line.glyphs.iter().filter(|g| g.id == id).count(), 2);
    assert_eq!(shown.iter().filter(|t| **t == "ো").count(), 0);
}

#[test]
fn draws_spaces_the_script_font_lacks_from_the_fallback() {
    // Noto Sans Devanagari has no thin space; Liberation Sans has.
    let names = pdf_font::scripts::fonts_for("गोपनीय\u{2009}मसौदा", true);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let lines = run(&names, &["गोपनीय\u{2009}मसौदा"]).unwrap();
    assert!(lines.lines[0].glyphs.iter().any(|g| g.font == 1));
}

#[test]
fn never_names_a_glyph_with_a_character_not_in_the_text() {
    // Khmer splits ើ and ៅ into a pre-base vowel and another vowel's glyph;
    // joiners and direction marks are drawn with the space glyph.
    for (names, text) in [
        (&["khmer-regular"][..], "កើត ពៅ"),
        (&["arabic-regular"][..], "پیش\u{200c}نویس ۱۲"),
        (&["devanagari-regular"][..], "क्\u{200d}ष"),
        (&["arabic-bold"][..], "مسودة\u{200f}"),
    ] {
        let lines = run(names, &[text]).unwrap();
        let mut pool: Vec<char> = split_vowels(text).chars().collect();
        for c in texts(&lines, &lines.lines[0]).concat().chars() {
            let at = pool.iter().position(|&p| p == c);
            assert!(at.is_some(), "{text}: {c:?} isn't in the text");
            pool.remove(at.unwrap());
        }
    }
}

#[test]
fn names_mirrored_brackets_in_right_to_left_text() {
    for (names, text) in [
        (
            &["arabic-regular", "liberation-sans-regular-ext"][..],
            "(صفحة 3)",
        ),
        (
            &["hebrew-regular", "liberation-sans-regular-ext"][..],
            "[טיוטה]",
        ),
        (&["arabic-bold", "liberation-sans-bold-ext"][..], "«مسودة»"),
    ] {
        let lines = run(names, &[text]).unwrap();
        let shown = texts(&lines, &lines.lines[0]);
        let mut got: Vec<char> = shown.concat().chars().collect();
        let mut want: Vec<char> = text.chars().collect();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want, "{text}: {shown:?}");
    }
}

#[test]
fn draws_digits_in_the_font_of_the_letter_before_them() {
    let names = ["arabic-regular", "liberation-sans-regular-ext"];
    // Noto Arabic has no '/': it falls back, the digits after it don't.
    for text in ["صفحة 3/10", "صفحة (3)"] {
        let lines = run(&names, &[text]).unwrap();
        let shown = texts(&lines, &lines.lines[0]);
        for (g, t) in lines.lines[0].glyphs.iter().zip(&shown) {
            if t.chars().all(|c| c.is_ascii_digit()) && !t.is_empty() {
                assert_eq!(g.font, 0, "{text}: {t}");
            }
        }
    }
}

#[test]
fn keeps_shared_indic_marks_with_their_letter() {
    // U+0951 is in Devanagari's block, and the Bengali and Tamil fonts have
    // it too: it's drawn on its letter, from that letter's font.
    for (names, text) in [
        (["bengali-regular", "devanagari-regular"], "ক\u{951}"),
        (["tamil-regular", "devanagari-regular"], "க\u{951}"),
    ] {
        let files: Vec<Vec<u8>> = names.iter().map(|n| font(n)).collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let (lines, used) = shape(&refs, &[text], None).unwrap();
        assert_eq!(used, [0], "{text}: only the script font");
        assert!(lines.lines[0].glyphs.iter().all(|g| g.id != 0), "{text}");
    }
    // Oriya's font hasn't it: refused, not drawn on its own.
    let error = run(&["oriya-regular", "devanagari-regular"], &["କ\u{951}"]);
    assert_eq!(error.unwrap_err(), Error::MissingGlyph('\u{951}'));
}

#[test]
fn shapes_through_format_characters_the_script_font_lacks() {
    let names = ["arabic-regular", "liberation-sans-regular-ext"];
    let ids = |names: &[&str], text| {
        let lines = run(names, &[text]).unwrap();
        let line = &lines.lines[0];
        assert!(line.glyphs.iter().all(|g| g.font == 0), "{text}: one font");
        line.glyphs.iter().map(|g| g.id).collect::<Vec<_>>()
    };
    // The letters keep their joined forms: the word isn't split by font.
    assert_eq!(ids(&names, "مس\u{AD}ودة"), ids(&names, "مسودة"));
    assert_eq!(ids(&names, "مس\u{2060}ودة"), ids(&names, "مسودة"));
    // A soft hyphen ends an Indic syllable, as in HarfBuzz: one font still.
    ids(
        &["devanagari-regular", "liberation-sans-regular-ext"],
        "क्\u{AD}ष",
    );
}

#[test]
fn keeps_combining_marks_with_their_letter() {
    let names = ["arabic-regular", "liberation-sans-regular-ext"];
    assert_eq!(
        run(&names, &["ب\u{301}"]).unwrap_err(),
        Error::MissingGlyph('\u{301}')
    );
    // Liberation Sans has the acute: shaped with its e, as é.
    let lines = run(&names, &["صفحة Cafe\u{301}"]).unwrap();
    let latin = lines.lines[0].glyphs.iter().filter(|g| g.font == 1).count();
    assert_eq!(latin, 4);
}

#[test]
fn reports_a_character_no_font_has() {
    assert_eq!(
        run(
            &["devanagari-regular", "liberation-sans-regular-ext"],
            &["पृष्ठ 中"]
        )
        .unwrap_err(),
        Error::MissingGlyph('中')
    );
    assert_eq!(
        shape(&[b"not a font"], &["a"], None).map(|_| ()),
        Err(Error::BadFont)
    );
}

#[test]
fn shapes_many_lines_with_shared_glyph_text() {
    let texts_in: Vec<String> = (1..=12).map(|n| format!("पृष्ठ {n}")).collect();
    let refs: Vec<&str> = texts_in.iter().map(String::as_str).collect();
    let lines = run(
        &["devanagari-regular", "liberation-sans-regular-ext"],
        &refs,
    )
    .unwrap();
    assert_eq!(lines.lines.len(), 12);
    // Each glyph is named once.
    let mut keys: Vec<(u8, u16)> = lines.text.iter().map(|(f, g, _)| (*f, *g)).collect();
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all);
    assert_eq!(Lines::decode(&lines.encode()), Some(lines));
}

#[test]
fn picks_regional_cjk_forms_by_language() {
    let bone = |language| ids(&["cjk-sample"], &["骨"], language)[0][0];
    let (chinese, japanese, traditional) = (bone(None), bone(Some("ja")), bone(Some("zh-TW")));
    assert_eq!(bone(Some("zh-CN")), chinese);
    assert!(chinese != japanese && japanese != traditional && chinese != traditional);
    // Kana makes a line Japanese, Hangul Korean, whatever the hint.
    let lines = ids(&["cjk-sample"], &["骨ドラフト", "骨 초안"], Some("zh-CN"));
    assert_eq!(lines[0][0], japanese);
    assert_eq!(lines[1][0], bone(Some("ko")));
}

#[test]
fn applies_the_language_to_cjk_text_only() {
    // Noto Sans Devanagari has Marathi forms: a browser's language mustn't
    // switch them in text that isn't CJK.
    let names = ["devanagari-regular"];
    assert_eq!(ids(&names, &["शल"], Some("mr")), ids(&names, &["शल"], None));
}

#[test]
fn shapes_cjk_with_latin_digits() {
    let names = ["cjk-sample", "liberation-sans-regular-ext"];
    let lines = run(&names, &["第 3 页", "骨"]).unwrap();
    let line = &lines.lines[0];
    let fonts: Vec<u8> = line.glyphs.iter().map(|g| g.font).collect();
    // Spaces stay in the CJK font; the digit falls back.
    assert_eq!(fonts, [0, 0, 1, 0, 0]);
    assert_eq!(texts(&lines, line).concat(), "第 3 页");
    assert_eq!(texts(&lines, &lines.lines[1]), ["骨"]);
}

#[test]
fn composes_decomposed_hangul_and_kana_in_one_slice() {
    // NFD, as macOS file names give it: composed in the font, as NFC is.
    let names = ["cjk-sample"];
    assert_eq!(
        ids(&names, &["\u{110e}\u{1169}\u{110b}\u{1161}\u{11ab}"], None),
        ids(&names, &["초안"], None)
    );
    assert_eq!(
        ids(&names, &["\u{3053}\u{3099}"], None),
        ids(&names, &["ご"], None)
    );
}

#[test]
fn keeps_a_variation_selector_with_its_ideograph() {
    // The SC face has no variant for this sequence: the base form is drawn.
    let names = ["cjk-sample", "liberation-sans-regular-ext"];
    let lines = run(&names, &["葛\u{e0100}"]).unwrap();
    let line = &lines.lines[0];
    assert!(line.glyphs.iter().all(|g| g.font == 0));
    // Copied back as typed, selector included.
    assert_eq!(texts(&lines, line).concat(), "葛\u{e0100}");
    assert_eq!(
        ids(&names, &["葛\u{e0100}"], None),
        ids(&names, &["葛"], None)
    );
}

#[test]
fn keeps_tone_marks_and_trailing_jamo_with_their_syllable() {
    let names = ["cjk-sample", "liberation-sans-regular-ext"];
    // A Middle Korean tone mark after a syllable, a Mandarin one after a
    // Han character, and a trailing jamo after a syllable: one font each.
    for text in ["가\u{302e}", "骨\u{302b}", "아\u{11ab}"] {
        let lines = run(&names, &[text]).unwrap();
        assert!(lines.lines[0].glyphs.iter().all(|g| g.font == 0), "{text}");
    }
    // In one font, a syllable plus trailing jamo composes to the precomposed
    // syllable. Across slices it is reported as unsupported (ADR 0022).
    assert_eq!(
        ids(&names, &["아\u{11ab}"], None),
        ids(&names, &["안"], None)
    );
}

#[test]
fn draws_a_trailing_jamo_after_other_letters_from_its_own_font() {
    // Liberation first: only the CJK font has the jamo.
    let names = ["liberation-sans-regular-ext", "cjk-sample"];
    let lines = run(&names, &["A\u{11ab}"]).unwrap();
    let fonts: Vec<u8> = lines.lines[0].glyphs.iter().map(|g| g.font).collect();
    assert_eq!(fonts, [0, 1]);
}
