# Roadmap

| Milestone | Scope | Status |
|---|---|---|
| M0 | Engine/web scaffold, CI, Pages deploy, Merge PDF | Done |
| M1 | Split, rotate, extract/delete pages, images → PDF, page numbers, watermark, lossless compression | Done |
| M2 | Page rendering (thumbnails, PDF → image, visual page organizer), image conversion | Done |
| M3 | Unlock (password removal), protect (AES-256, permissions) | Done |
| UI | Design pass: visual system, motion, optimistic feedback, progress for long jobs | Done |
| M4 | DOCX → PDF with real text: style resolution, line breaking, pagination, font subsetting | Done |
| M5 | PDF → DOCX: reading order, paragraphs, headings, lists, tables | Done |
| M6 | Offline support (service worker), lossy image recompression, performance pass | Done |
| M7 | Fill & Sign: fill and lock form fields, place text, dates, ticks and signatures on any PDF | Done |
| M8 | Redact: remove text, drawings and pictures under marked areas and found text, with metadata cleanup (ADR 0032) | In progress |

## Targets

- No file data leaves the device. Enforced by CSP and by an e2e check on every test.
- Home page JS ≤ 80 KB gzip. Engines and tools load on demand. Budgets live in `web/size-budget.json`.
- No long tasks on the main thread during processing. All parsing and encoding runs in workers.
- Every generated PDF passes `qpdf --check`. Every generated DOCX opens in LibreOffice (from M5).

## Technical approach for later milestones

**Rendering (M2).** `hayro` in a separate render engine, chosen over pdf.js after measuring both (ADR 0005). This is the only place where a large third-party engine is justified: browsers expose no PDF rasteriser. Pixels are encoded by the browser (`OffscreenCanvas.convertToBlob`). Image conversion uses the browser's codecs in a worker with no WASM (ADR 0006).

**Encryption (M3).** Decryption is provided by `hayro-syntax`. Writing uses AES-256 (revision 6, ISO 32000-2 §7.6.4) with RustCrypto: see ADR 0007.

**DOCX → PDF (M4).** Own layout engine: see ADR 0009.
- Style resolution follows ECMA-376 order: document defaults → paragraph style chain → character style chain → direct formatting.
- Greedy line breaking (UAX #14 opportunities), as Word does; Knuth–Plass would move breaks away from Word's.
- No shaping: advance widths only, matching Word's defaults (no kerning, no ligatures).
- Own TrueType reader and subsetter; fonts embedded as CIDFontType2 with a ToUnicode map, so text stays selectable.
- Metric-compatible open fonts (Carlito, Caladea, Liberation), cut at build time and fetched per document, keep line and page breaks close to Word.
- Delivered in steps: text, styles and page setup first; then lists, tabs, keep rules, headers and footers, links and outline; then tables; then pictures and footnotes.

**PDF → DOCX (M5).** Own extraction and reflow: see ADR 0010.
- Characters are grouped into lines by baseline; reading order comes from recursive XY-cut.
- Paragraphs are detected from spacing and indentation, headings from relative font size and weight, and lists from markers plus hanging indents.
- Tables come from ruling lines and column alignment.
- Scanned documents without a text layer are reported; OCR is out of scope.
- Delivered in steps: text, paragraphs, headings and page setup first; then lists and tables; then pictures, links, and repeated headers and footers.

## Known limitations

- Merge and split carry bookmarks, form fields and page labels (ADR 0023), not tags, layers or attachments. Links to pages left out of a part become null. Form scripts aren't updated for fields renamed in a merge.
- Text stamps (page numbers, watermark) cover Latin, Greek, Cyrillic and Vietnamese (ADR 0020) and the scripts that need shaping: Indic, Sinhala, Thai, Lao, Khmer, Myanmar, Arabic and Hebrew (ADR 0021), and Chinese, Japanese and Korean (ADR 0022), horizontal only. Urdu is drawn in Naskh, not Nastaliq.
- Filling forms (ADR 0024) doesn't run form scripts, so calculated fields aren't updated; signature fields take a signature picture over them (ADR 0026), not a digital signature. In tagged PDFs, locked answers aren't tagged, so screen readers skip them.
- Legacy `.doc` (pre-2007 binary) isn't supported.
- PDF to Word rebuilds an editable document rather than copying the look: fonts keep their names but aren't embedded, and lines rewrap in Word. Tables inside a table cell become that cell's text, a table continuing on the next page joins the one before only when nothing stands between them, and borderless tables are found only when every cell holds one line. Pictures drawn turned or behind text, some image formats, and vector drawings other than tables are left out, and headers that change from page to page stay in the body (ADR 0010 lists the cases).
- In Word to PDF, text flows beside a picture only on one side, around its box, within the picture's own paragraph, in the body, and only when the picture is placed from its paragraph's top and stays within the top half of the text area; the next paragraph starts below it, and other pictures get a line of their own. Charts, shapes, text boxes and EMF/WMF images are left out and reported. Floating tables stay in the text flow. List numbers in other scripts (Chinese, Japanese, Korean, Hebrew, Arabic, Hindi, Thai) and enclosed or full-width digits are written as decimal; cardinal and ordinal words are in English. Fields other than page numbers, such as contents page numbers and dates, show the result Word last stored. Footnotes are measured at the first section's width, and numbering that restarts on each page continues; endnotes always go at the end of the document.
