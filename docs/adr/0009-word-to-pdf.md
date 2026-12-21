# 0009. Word to PDF: own layout engine with bundled metric-compatible fonts

- Status: accepted
- Date: 2026-12-20

## Context
Word to PDF has to lay a `.docx` out the way Word does, offline, with text that stays selectable and searchable. Browsers expose no Office renderer. Word's own layout isn't specified beyond ECMA-376's markup, so the target is "close to Word" on fonts, line breaks and page breaks, not pixel identity.

Three parts are needed: an OOXML reader, a typesetter (measure, break lines, paginate) and a PDF writer that embeds fonts. The PDF writer exists already (`pdf-writer`).

## Options

Sizes are wasm, `opt-level="z"`, LTO, `wasm-opt -Oz`, gzip -9, each next to a 5.3 KB baseline.

| Part | Candidate | gzip | Notes |
|---|---|---:|---|
| XML | `quick-xml` 0.42 | 19.9 KB | Streaming, namespace resolution, MIT |
| | `roxmltree` | 25.9 KB | DOM only, needs the whole part in memory twice |
| | `xmlparser` | 17.7 KB | Tokens only: entities and namespaces by hand |
| Fonts | `rustybuzz` | 218 KB | Full shaping; not needed for Latin, Greek, Cyrillic without kerning |
| | `subsetter` (default / no default features) | 201 / 56 KB | Subsets CFF too, which these fonts don't use |
| | `ttf-parser` | 41 KB | Parsing only; subsetting still to write |
| | Own reader + `glyf` subsetter | 14.9 KB | cmap 4/12, hmtx, hhea, OS/2, post; composite closure |
| Line breaks | `unicode-linebreak` 0.1.5 | 11.3 KB | UAX #14 pair table |
| | Hand-written spaces-and-hyphens | ~1 KB | Wrong for CJK, slashes, quotes, non-breaking spaces |

The chosen set (pdf-writer, quick-xml, unicode-linebreak, miniz_oxide inflate, own font code) measured **69.7 KB** in the spike; the shipped engine with the docx reader is **153 KB** gzip (lists, tabs, keep rules, headers and footers, fields, links, outline and tables included).

Fonts: Word documents name Calibri, Cambria, Arial, Times New Roman and Courier New far more than any others. Their metric-compatible open counterparts are Carlito, Caladea and Liberation Sans, Serif and Mono (OFL 1.1): same advance widths, so the same line and page breaks. Full Carlito is about 261 KB gzip per face, too much to fetch for every document.

## Decision
- **Own engine in two crates.** `typeset` holds the document model, font reader and subsetter, line breaking, pagination and the PDF writer; `docx` reads the package into that model. Each can be tested alone, and a later reader (another input format) reuses `typeset`.
- **Style resolution in ECMA-376 order**: document defaults, paragraph style chain, character style chain, direct formatting. Toggle properties (bold, italic, caps) XOR along the style chain; direct formatting is absolute. Theme fonts are resolved through the theme part.
- **Greedy line breaking**, as Word does, rather than Knuth–Plass: optimal breaking produces different breaks from Word's and moves page breaks. Justification stretches the spaces of every line except the last. A line broken at a soft hyphen shows a hyphen, and its width counts toward the fit.
- **List labels from `numbering.xml`.** Counters belong to the abstract numbering, so lists that share one continue each other; a `startOverride` restarts its list on first use, and deeper levels restart unless `lvlRestart` says otherwise. Decimal, letters and roman numerals are formatted; other formats are written as decimal and reported. Symbol and Wingdings bullets map to Unicode and are drawn in the text's font. A level's paragraph properties sit between the style and direct formatting when the paragraph names the list, and below the style when its style does (§17.7.2).
- **Tab stops** are measured from the left margin and merge along the style chain (`clear` removes an inherited stop). Left, centre, right and decimal stops are laid out with dot, hyphen, underscore and middle-dot leaders; bar tabs are ignored. Default stops follow the last custom stop, and the hanging indent is a stop on the first line.
- **Keep rules** are checked where a chain of kept paragraphs starts. If the chain (each paragraph kept with the next, plus the first lines of the one after) or a paragraph kept together doesn't fit, it starts a new page, unless it wouldn't fit on an empty page either. A page break before a paragraph ends the chain. A paragraph that is only kept with the next and is long enough to split isn't moved; Word would move just its last lines. Paragraphs are measured just ahead of placement, as far as a chain reaches and at most a page, so memory stays bounded.
- **Headers and footers** follow Word's rules: a section without its own reference of a type inherits the previous section's; the first-page variant applies only with `titlePg`, the even-page one only with `evenAndOddHeaders`, and a missing one is empty. The header starts at its distance from the top edge, the footer ends at its distance from the bottom, and either pushes the body inward when taller than the margin leaves room for, unless that page margin is negative. Sections that inherit a header share its blocks. Headers and footers are drawn after the body, once the page count is known.
- **Page fields.** `PAGE`, `NUMPAGES` and `SECTIONPAGES`, in complex or simple field form, are laid out live with their `\*` format switch; numbering restarts and formats come from `pgNumType`. A field's width leaves room for the next page number and the total. When the body itself holds a count field, layout runs again with the totals of the previous pass, at most three more times, until they settle; the earlier pass is freed first. A field nested in another field's instructions is part of them and isn't shown. Other fields (`PAGEREF`, `TOC`, `DATE`) keep the result Word stored, as Word does when it exports without updating fields.
- **Section starts.** `continuous` keeps the current page; `oddPage` and `evenPage` insert a blank page, which belongs to the previous section, when the next page number has the wrong parity (`nextColumn` starts a page: no columns).
- **Links and outline.** `w:hyperlink` and `HYPERLINK` fields become link annotations. External targets are written only for `http`, `https` and `mailto`, so a document can't carry a `javascript:` or `file:` action into the PDF, and are percent-encoded to 7-bit ASCII as URI actions require; internal targets go to the bookmarked paragraph. Header and footer parts resolve links through their own relationships. Paragraphs with an outline level (from the style or direct) become the PDF outline, opened by default.
- **Tables** are laid out on the grid Word saves (`tblGrid`), not re-measured from their content: Word stores the result of its autofit there, and redoing autofit would move columns. Columns the grid lacks take a cell's preferred width. Cells span columns (`gridSpan`, and legacy `hMerge`) and rows (`vMerge`); a row is as tall as its tallest single-row cell, or its exact or minimum height, and a merged cell taller than its rows stretches the last. Text wraps inside the cell's margins, and cells hold any blocks, nested tables included. Borders are centred on cell edges, and horizontal ones take half their width inside the row, as in Word. Table styles apply in §17.7.6 order: the whole table, then column and row bands, first and last columns, first and last rows, then corner cells, each only where `tblLook` turns it on; a cell's own properties go on top. A table style's paragraph and run properties override the document's default paragraph style but not another style. Automatic text colour is white on a dark fill. Documents from before Word 2013 (`compatibilityMode` below 15) line up the first cell's text, not its border, with the indent.
- **Table pagination.** A paragraph kept with the next keeps the table's first rows with it. A row that doesn't fit splits across pages, line by line in each cell, unless it can't split (`cantSplit`) or has an exact height; then it moves whole. Rows joined by a vertical merge move together. Leading header rows (`tblHeader`) repeat at the top of each page the table continues on.
- **No shaping.** Advance widths from `hmtx`, no kerning or ligatures. Word applies neither by default, so breaks match. Complex scripts (Arabic, Indic) are out of scope.
- **Fonts cut at build time** by `scripts/cut-fonts.py` (fontTools, dev only) into WOFF 1.0: a Latin file per face (19–55 KB) and an `-ext` file adding Greek, Cyrillic and Vietnamese (59–106 KB). Hinting and layout tables are dropped. The fonts belong to `typeset` (its tests read them) and are served from the docx engine's folder; they move to a neutral place if a second reader arrives. The worker fetches only the files a document uses, after the engine lists them, and caches them for its lifetime. WOFF 1.0 is zlib per table, which the engine inflates with the `miniz_oxide` it already links; WOFF 2 would need Brotli and a glyph transform decoder.
- **Unknown fonts** map by the font table's family class (roman, swiss, modern) to Liberation Serif, Sans or Mono, and the tool reports the substitution. Aptos, Word's newer default, has no open metric-compatible counterpart and is replaced by Liberation Sans.
- **Fonts embedded as CIDFontType2** subsets (Identity-H, `W` widths, `ToUnicode`), so text can be copied and searched.
- **Streams are written uncompressed** and the feature passes the result through the PDF engine's `compress` (ADR 0004): engines stay independent and deflate stays in the browser.
- **OFL naming.** Carlito and Liberation reserve their names; the cut files are Modified Versions, so they are renamed (DT Sans; DT Grotesk, DT Roman, DT Mono), and PDFs name the embedded subsets the same way.

## Consequences
- The docx engine is a separate wasm (153 KB gzip; headers, footers, fields, links and outline add 13.6 KB, tables 13.5 KB), loaded only by Word to PDF. It exposes a `Conversion` class: the document is read once, its font list is asked for, then it renders with the downloaded files. Fonts are budgeted per file at served size (`documentFont`, 110 000 bytes, just above the largest file so a larger cut shows up).
- Untrusted input is bounded: 32 MB per inflated part, 64 MB per archive, 500 000 elements per XML part. Past those the conversion fails with `too_large`.
- A typical document fetches two to four Latin files, 100–200 KB, once per session.
- Documents set in fonts outside the five families, Aptos included, keep their structure but break lines differently from Word.
- Out of scope for M4: text wrapping around objects, text boxes, charts, equations, comments, columns, right-to-left and complex scripts, legacy `.doc`. Tracked changes are shown accepted. Pictures and footnotes follow in a later step; they are counted and reported. Floating tables are placed in the text flow; diagonal cell borders and vertical cell text aren't drawn, and border styles (double, dashed) are drawn as single lines of their width. Fields other than page numbers show their stored result. Line-based spacing (`beforeLines`, used by CJK templates) isn't read.
