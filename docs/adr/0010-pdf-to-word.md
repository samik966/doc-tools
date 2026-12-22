# 0010. PDF to Word: own text extraction and reflow

- Status: accepted
- Date: 2026-12-22

## Context
A PDF holds positioned glyphs, not paragraphs: no lines, reading order, columns or headings. To give an editable Word document, the converter has to rebuild that structure from geometry and typography, offline. The target is an editable document close to the original, not a visual copy: text frames or absolute positioning would look closer but can't be edited as text.

## Options

| Part | Candidate | Notes |
|---|---|---|
| Parsing | `hayro-syntax` | Already used by the PDF engines: objects, streams, filters, decryption, typed content operators |
| CMaps | `hayro-cmap` | Full CMap reader with the predefined CJK CMaps; only `ToUnicode` and embedded `Encoding` CMaps are needed here |
| | Own CMap reader | `codespacerange`, `bfchar`, `bfrange`, `cidchar`, `cidrange`: about 300 lines |
| Text extraction | `pdf-extract` | Brings a second PDF parser (`lopdf`); plain text without positions or styles |
| Writing | `docx-rs` | Builder for the full model; the five parts needed are plain strings |

A spike with `hayro-syntax`, `hayro-cmap` and a minimal text loop measured 115 KB gzip (wasm, `opt-level="z"`, LTO, `wasm-opt -Oz`, gzip -9). `hayro-cmap` also carries the predefined CJK CMaps, which only a later CJK step would need; the own reader covers the embedded maps.

## Decision
- **One crate, `pdf-docx`**, on `hayro-syntax`, with no other dependency. It returns the package's parts; the worker deflates them with `CompressionStream('deflate-raw')` and zips them (`platform/zip.ts`), as the PDF engines leave compression to the browser (ADR 0004).
- **Text from the content stream.** The text state, matrices and `q`/`Q` stack follow ISO 32000-1 §9.3–9.4; form XObjects are read recursively. Each character gets its position, advance, size, colour and font. Unicode comes from `ToUnicode`, else the font's encoding (Standard, WinAnsi or MacRoman, Annex D) with `Differences` through a built-in table of about 280 glyph names (Latin-1, WinAnsi, accented letters, ligatures) and `uniXXXX`/`uXXXX` names, else WinAnsi for symbolic fonts without an encoding; characters none of these explain are counted and reported. CIDFonts read embedded CMaps, Identity and the UCS-2 and UTF-16 ones; other predefined CJK CMaps, some of mixed code lengths, are counted as unknown text. Widths are looked up by CID. Text in Separation, DeviceN, Indexed, Pattern or Lab colour is written black. Characters outside the page as shown (cropped away) are left out. A page whose text is mostly turned is read at the quarter turn that sets the most upright, as a reader turns the page; other turned characters are left out and reported.
- **Lines and reading order.** Characters on one baseline join into fragments while gaps stay under 1.5 em; fragments join into lines by baseline. Reading order is a recursive XY-cut: a vertical gutter of at least 1 em splits columns when it is as wide as the widest gap between lines, and every side reads as prose (most of its lines fill its width); every gap as wide as the widest is cut at once, so a region of many equal gaps takes one pass; otherwise regions are split at gaps between lines. Short entries either side of a gap are a list or a table and read by rows.
- **Paragraphs.** A line continues the paragraph above unless the column or page changes, the line pitch or size changes, the indent changes past the second line, the line above ends short of the column, it ends in a dot leader or holds parts far apart on its baseline (a form or table row; a raised note mark doesn't count), or a bold line meets a regular one. A paragraph that fills the last line of a column or page without ending a sentence, followed by a lowercase start, continues there. Lines in a fixed-pitch font stay as they are, one per paragraph. A line-end hyphen or soft hyphen before a lowercase letter is removed, trailing spaces aside.
- **Paragraph properties** come from the lines against their column or the page's text area: alignment (justified when every line but the last is full), left and first-line indent, space before from the gap to the paragraph above, and the line pitch as an at-least spacing.
- **Headings.** Paragraphs of at most 200 characters not ending in `.`, `,` or `;` become `Heading1`–`Heading6` when they are at least 1.15 times the body size, or bold at 0.95 times it or more and at most 120 characters; they are ranked by size, then weight. Questions and lead-ins (`?`, `:`) can be headings. The body size is the one with the most characters. Headings carry `outlineLvl`, so Word's navigation pane lists them.
- **Page setup.** Each page size becomes a section. Margins are the median of the text areas of the pages of that size, the bottom one from the fullest page, scaled down if together they would leave less than a third of the page. Each PDF page starts a new page in Word, unless a paragraph carries over onto it.
- **Fonts.** Run fonts keep the PDF's family name without subset tag or style suffix; the standard 14 map to Arial, Times New Roman and Courier New. Bold and italic come from the name, the descriptor's flags, weight and italic angle, and from fill-and-stroke rendering. The most used font and size become the document defaults, so runs carry only differences.

## Consequences
- The engine is a separate wasm, 142 KB gzip, loaded only by PDF to Word.
- Untrusted input is bounded by a work budget of 16 million operators and characters over the whole document, each form drawn counting 128 more, which covers about 3,000 full pages and forms nested and drawn over and over; past it the conversion fails with `too_large`. Nested form XObjects stop at depth 8 and saved graphics states at 256; a form's unmatched `q` doesn't reach outside it.
- Scanned pages are reported; OCR is out of scope.
- Lists, tables, pictures, links, and headers and footers repeated on every page come in later steps; until then lists are kept as paragraphs with their markers and hanging indent, and table cells are read row by row.
