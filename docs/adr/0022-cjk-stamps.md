# 0022. Chinese, Japanese and Korean in stamps

- Status: accepted
- Date: 2026-12-25

## Context
The shape engine (ADR 0021) draws page numbers and watermarks in the scripts that need shaping, one bundled Noto Sans file per script and weight. Chinese, Japanese and Korean don't fit that pattern:
- Noto Sans CJK has about 65,000 glyphs. The source is a CFF collection of 19 MB per weight, and the engine embeds only TrueType (`glyf`) fonts.
- One Chinese character has up to five regional forms: Simplified and Traditional Chinese, Hong Kong, Japanese and Korean. The same code point is drawn differently in each.

A stamp holds a few characters, so most of the font is never needed.

## Options
1. **A common-character subset** (GB 2312, JIS X 0208, KS X 1001), about 10,000 characters. It is still several MB per weight, and any other character fails.
2. **The whole font in slices.** Each file covers a fixed range of code points, and a stamp downloads only the slices its characters fall in.
3. **Frequency-ordered slices**, as web font services cut them. The most common characters share the first slices. This needs frequency data and a lookup table from character to slice. A stamp's few characters save little over fixed ranges of the same file size.

For the regional forms:
- **One font per region:** five times the files.
- **One font, with the `locl` feature selected by language:** every Noto Sans CJK face carries the other regions' forms behind `locl`.

## Decision
Option 2, and one font with `locl`.

**Cutting.** `scripts/cut-cjk.py` cuts the SC face of Debian and Ubuntu's `fonts-noto-cjk` (1:20230817+repack1-3, Noto Sans CJK 2.004). It checks the source by SHA-256.
- Each 128-code-point slice of the CJK ranges (`pdf_font::scripts::CJK`) that the font covers becomes `cjk-<style>-<slice>.woff`, regular and bold, with the slice number in hex. That is 708 slices per weight, 12 MB per weight in all. They average 17 KB, and Chinese slices are about 45 KB. The Hangul jamo slice is the largest, at 132 KB: it holds the positional forms that draw a decomposed syllable as one block.
- The Hangul jamo (U+1100–11FF, Extended-A and -B and the tone marks U+302E–302F included) are one slice, and so are punctuation, the kana and their voiced sound marks (U+3000–30FF). Decomposed text, as macOS file names give it, then shapes in one font, which composes it.
- Each slice also holds the space and the no-break space, like every script font, and the ideographic and Hangul tone marks (U+302A–302F), which are shaped with the character before them, in its font.
- A trailing jamo after a precomposed syllable must be in that syllable's font, or the text is reported as unsupported; drawn in another font, it would stand apart. NFC composes such a pair, so typed Korean doesn't have one. Drawing the syllable from the jamo slice doesn't help: harfrust splits it into jamo but leaves the trailing one in its standalone form.
- Outlines are converted from CFF to TrueType quadratics, to within one font unit (fontTools `cu2qu`).
- Hinting, vertical metrics and the layout features horizontal text doesn't use are dropped. `locl` and `ccmp` are kept, as are the Hangul jamo features.
- Timestamps are fixed, so a cut is reproducible byte for byte.

The OFL reserves the name "Source" for Noto Sans CJK, which comes from Adobe's Source Han Sans. The cut files keep the name Noto Sans CJK SC, which doesn't use it.

**Build.** The 1,416 slices (24 MB) aren't committed.
- CI cuts them in the web job. It caches them by the script and fontTools' pinned version. fontTools is installed into a virtual environment, pinned by hash. A cold cut takes about 3 minutes.
- `vite/cjk-fonts.ts` emits the slices into one folder, `assets/cjk-<hash>/`, with the hash taken over all of them. It defines `__CJK_FONTS__` as that folder.
- `platform/fonts.ts` builds a slice's URL from its name, so no list of 1,400 file names ships in a script.
- A slice the font has nothing in isn't built. The build defines the slices it has, as hex runs next to the folder (about 330 characters), so the page doesn't fetch those it lacks and their text is reported as `unsupported_text`. A build without the slices (a local checkout that hasn't run the script) does the same. A built slice that fails to download, such as one whose release has since been replaced, is a download error.

**Font choice.** `fonts_for` names each CJK character's slice, in order of first use.
- Latin digits and punctuation take Liberation Sans, which is listed as for other scripts.
- Fullwidth forms and CJK punctuation come from their own slices.

**Regional forms.** The shape engine sets a language on CJK pieces only. A browser's language must not switch another script's forms (Noto Sans Devanagari has Marathi forms, for example).
- A line with kana is Japanese, and one with Hangul is Korean.
- Otherwise the browser's language decides (`zh-TW`, `zh-HK`, `ja`, `ko`, …). With no CJK language, the SC face's Simplified Chinese forms are used.

**Offline.** The slices stay out of the service worker's file list, which has a 4 KB budget.
- The worker stores fetched files under the release's CJK folder, as it stores listed hashed files.
- A release's record names its folder, so retiring a release keeps the folders of the current and previous releases.
- On an update to new slices, the slices used before are fetched again by name from the new folder.

## Consequences
- A first stamp in CJK downloads the shape engine and one slice per 128-code-point range its characters use: about 90 KB for 草稿, against 12 MB for the whole font.
- The page-number and watermark hints list CJK as supported.
- A cold CI run spends about 3 minutes cutting, and a cache hit spends none. A new `fonts-noto-cjk` on the runners fails the checksum until the script is updated.
- Two workers fetch each slice (shape, then PDF); the second request is answered by the HTTP or service-worker cache.
- Vertical writing isn't drawn: vertical forms and metrics are cut. Han characters outside the font's coverage, mostly rare ones in Extensions B and later, fail with `unsupported_text`.
- Ideographic variation sequences: the SC face carries 25 of them, against the JP face's 14,787. Others draw the base character's standard form; the selector stays with its character and in the copied text.
