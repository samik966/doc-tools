# 0021. Shaped text in stamps

- Status: accepted
- Date: 2026-12-25

## Context
Page numbers and watermarks draw text with one embedded font, one glyph per character, left to right (ADR 0020). That fits Latin, Greek and Cyrillic, but not scripts whose glyphs depend on their neighbours or that run right to left:
- Devanagari and the other Indic scripts form conjuncts and reorder vowel signs.
- Arabic letters join, each in one of four forms.
- Thai and Lao stack marks.
- Arabic and Hebrew run right to left, with numbers inside them still left to right.

Drawing them character by character gives text that is unreadable or reversed. No browser API returns shaped glyphs: canvas only paints pixels, and `Intl.Segmenter` gives graphemes, not glyphs.

## Options
1. **Shaping in the PDF engine.** Every tool that loads the PDF engine (merge, split, compress, …) would download the shaper, which is larger than the engine itself.
2. **A separate shape engine, loaded only for text that needs it.** The feature chains it before the PDF engine.
3. **Shaping in JavaScript** (harfbuzzjs, a C++ build to wasm). It does the same work, adds a C++ toolchain to the build, and the output still has to cross into the PDF engine.

The shapers measured (in `docs/DEPENDENCIES.md`):
- `harfrust` 0.16: 291 KB gzip.
- `swash` 0.2: 85.6 KB, but it differed from harfrust on 3 of 36 test words.
- `allsorts` 0.17: 329 KB, 50 crates.
- `rustybuzz`: unmaintained since 2024, superseded by harfrust.

## Decision
Option 2, with `harfrust` (the HarfBuzz project's Rust port) for shaping and `unicode-bidi` for the Unicode Bidirectional Algorithm.

**Fonts.** `scripts/cut-fonts.py` cuts Noto Sans, regular and bold, for 16 scripts into `web/src/platform/fonts/<script>-<style>.woff`. Each file keeps the script's blocks (for the Indic scripts, also the dandas and the stress and Vedic marks they share), the digits and punctuation the font draws, and the GSUB, GPOS and GDEF tables; hinting is dropped. Files are 8–69 KB. Noto reserves no font name under the OFL, so the cut files keep their names. Urdu uses Noto Sans Arabic (Naskh): a Nastaliq font is several times larger.

**Font choice** (`pdf_font::scripts`):
- `fonts_for(text, bold)` lists the script fonts the text needs, in order of first use, then Liberation Sans for any other letters.
- Each letter takes the first font in the list that has it.
- Digits, spaces and punctuation take the font of the letter before them (or else after them) when that font has them, so "पृष्ठ 3" stays in one design. Format characters (soft hyphens, joiners, direction marks) always do: drawn as nothing, in another font they'd split the word.
- A combining accent goes with its letter, in that letter's font, or fails with `unsupported_text`: on its own it would be shaped with no base. The stress and Vedic marks Indic scripts share (U+0951–U+0954, U+1CD0–U+1CFF) count as such accents, like the dandas belonging to no script, though Unicode puts them in Devanagari's blocks.
- The Indic dandas belong to no script and follow their neighbours.
- `needs_shaping(text)` tells the feature whether to call the shape engine at all.

**Shape engine** (`engine/crates/text-shape`, `engine/wasm/shape`):
- Each line is split into runs of one direction by UAX #9, each run into pieces of one font, and each piece is shaped by harfrust with its direction and guessed script.
- A piece the font can't shape fails with `bad_request` rather than leaving a gap.
- The output (`pdf_font::lines`) is glyphs in visual order with positions in ems, plus the text each glyph stands for, and the list of fonts the glyphs come from. Candidates nothing was drawn from (often Liberation Sans, listed because some script fonts lack digits) are dropped: the PDF engine neither downloads nor embeds them. A glyph that the font's cmap gives to a character stands for that character wherever it's drawn for it, or for its mirror partner where a right-to-left run draws a bracket mirrored, and for nothing where it's drawn for another character (Khmer's split vowels). The zero-width space glyphs that joiners and direction marks come out as aren't drawn. Two-part vowels count as the parts shaping splits them into (Bengali ো as ে and া; Thai ำ as ํ and า). A glyph named in an earlier cluster keeps that text. The rest of a cluster (conjuncts, ligatures, positional forms) goes to the one glyph neither owned nor named. With several such glyphs, which draws what is unknown and a guess would stick for every later use of the glyph, so they stay unnamed and `ActualText` alone carries that text. So a glyph shared by several clusters maps the same way in each.

**Feature chaining.** For text that `needs_shaping`, Page Numbers asks the PDF engine for each page's text (`page_texts`, the same `{n}` and `{total}` expansion the engine uses), has the shape engine shape those lines, and passes the result with the font names to `page_numbers`; Watermark does the same with one line. Other text takes the path of ADR 0020 unchanged.

**Drawing** (`pdf-ops` stamps):
- The PDF engine downloads the same fonts by name and subsets each one, renumbered, to the glyphs the lines use.
- It draws glyph by glyph, each with its own text matrix, switching fonts as needed.
- Each line sits in a `/Span` marked-content sequence whose `/ActualText` is the line's text in logical order, so selection and copying give the text as typed. `ToUnicode` carries the per-glyph text as well, for readers that ignore `ActualText`.
- Page numbers are sized from the widest shaped line, as before. Fonts are named by their PostScript names (`NotoSansDevanagari-Regular`).

## Consequences
- **Size.**
  - A first stamp in such a script downloads the shape engine (335 KB gzip, budget 340,000) and one or two fonts; the service worker keeps them for offline use.
  - Tools that don't stamp such text load nothing new.
  - The PDF engine grows from 190.4 to 198.6 KB gzip for the shaped path (line decoding, several subsets, glyph drawing, `ActualText`, PostScript names); its budget rises from 193,000 to 201,000.
- **Copying.**
  - Poppler's `pdftotext` reverses the characters of right-to-left `ActualText`, as its own reordering expects glyph text in visual order.
  - pypdf, which ignores `ActualText`, reads the `ToUnicode` text: no character that isn't in the text, in visual order (a pre-base vowel sign comes before its consonant); some conjuncts' letters are missing.
  - Left-to-right scripts copy correctly in both.
- **CJK still fails** with `unsupported_text`: its fonts are too large to fetch whole and need slices.
- **Mixing scripts.** One line can mix scripts, each in its own font. Text in a script outside the list (Ethiopic, Tibetan, emoji) also fails with `unsupported_text`.
