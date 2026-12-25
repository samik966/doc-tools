# 0020. Embedded fonts for text stamps

- Status: accepted
- Date: 2026-12-24

## Context
Page numbers and watermarks were written in the standard Helvetica, unembedded, with WinAnsi encoding, so text outside Latin-1 (Polish, Czech, Greek, Russian, Vietnamese) failed with `UnsupportedText`. The page-number formats were fixed English choices. Word to PDF already embeds subset TrueType fonts (ADR 0009) and bundles Liberation Sans, which has Helvetica's widths, with an `-ext` cut covering Latin Extended, Greek, Cyrillic and Vietnamese.

## Options
1. **Keep Helvetica.** Most of Europe and all of Greek and Cyrillic stay out.
2. **Always embed Liberation Sans.** Every stamped file grows by a subset font of a few KB, and the font is downloaded even for text Helvetica shows.
3. **Helvetica where it can show the text, Liberation Sans otherwise.** Files and downloads stay as they were for Latin-1 text.

## Decision
Option 3.
- **Shared font crate.** The TrueType and WOFF reader, the subsetter and the Type 0 font writer (`CIDFontType2`, `Identity-H`, glyph widths, `ToUnicode`) move from `typeset` into `engine/crates/pdf-font`, used by `typeset` and `pdf-ops`. The `cmap` is now looked up per character with a binary search over the font's format 4 or 12 subtable instead of being expanded into a map of every character.
- **Choosing the font.** `stamp_font(text, bold)` returns `None` when WinAnsi can encode the text, else the bundled file: `liberation-sans-regular-ext` for page numbers, `liberation-sans-bold-ext` for watermarks. The PDF worker downloads that file (`platform/fonts.ts`, shared with the Word worker; the fonts move to `web/src/platform/fonts`) and passes it to `page_numbers` or `watermark`. Page-number templates are checked together with the digits they gain.
- **Renumbered subsets.** The PDF engine leaves compression to the browser, so a stamp's font program is written as it is. Word to PDF's subsets keep every glyph id, with empty outlines for the unused ones, which leaves a `loca` and an `hmtx` row per glyph: about 19 KB for Liberation Sans before compression. A stamp knows its characters before it draws (the template and the ten digits, or the watermark text), so its subset keeps only those glyphs and their composite components, renumbered from 1 in id order, with component references rewritten. A line mixing Cyrillic, Greek, Vietnamese and Polish, with the digits, takes about 4 KB. Word to PDF keeps the original ids: its layout is drawn with them, and its output is compressed afterwards.
- **Writing.** The stamp draws the subset's glyph ids as two-byte codes, and writes the font once, after the pages. The font is named `DTGrotesk-Regular` or `DTGrotesk-Bold`, as in Word to PDF: the cut files are renamed Modified Versions under the OFL (ADR 0009). Text the font lacks (Devanagari, Arabic, Hebrew, Thai, CJK) still fails with `UnsupportedText`.
- **Custom page-number format.** Page Numbers gains a Custom choice: free text with `{n}` and `{total}`, up to 60 characters.

## Consequences
- The PDF engine grows by about 12.9 KB gzip (177.4 to 190.3 KB, by `build-engine.sh`); its budget rises from 180,000 to 193,000 bytes. The Word engine shrinks by about 2 KB, from the `cmap` change.
- A stamp outside Latin-1 downloads one font of about 61 KB once, then it's cached and works offline. Its output embeds a subset of a few KB.
- Scripts that need shaping (Indic, Arabic, Hebrew, Thai) and CJK need further work: a shaping engine and script fonts, and CJK fonts loaded in slices.
