# Roadmap

| Milestone | Scope | Status |
|---|---|---|
| M0 | Engine/web scaffold, CI, Pages deploy, Merge PDF | Done |
| M1 | Split, rotate, extract/delete pages, images → PDF, page numbers, watermark, lossless compression | Done |
| M2 | Page rendering (thumbnails, PDF → image, visual page organizer), image conversion | Done |
| M3 | Unlock (password removal), protect (AES-256, permissions) | Done |
| UI | Design pass: visual system, motion, optimistic feedback, progress for long jobs | Planned |
| M4 | DOCX → PDF with real text: style resolution, line breaking, pagination, font subsetting | Planned |
| M5 | PDF → DOCX: reading order, paragraphs, headings, lists, tables | Planned |
| M6 | Offline support (service worker), lossy image recompression, performance pass | Planned |

## Targets

- No file data leaves the device. Enforced by CSP and by an e2e check on every test.
- Home page JS ≤ 80 KB gzip. Engines and tools load on demand. Budgets live in `web/size-budget.json`.
- No long tasks on the main thread during processing. All parsing and encoding runs in workers.
- Every generated PDF passes `qpdf --check`. Every generated DOCX opens in LibreOffice (from M4).

## Technical approach for later milestones

**Rendering (M2).** `hayro` in a separate render engine, chosen over pdf.js after measuring both (ADR 0005). This is the only place where a large third-party engine is justified: browsers expose no PDF rasteriser. Pixels are encoded by the browser (`OffscreenCanvas.convertToBlob`). Image conversion uses the browser's codecs in a worker with no WASM (ADR 0006).

**Encryption (M3).** Decryption is provided by `hayro-syntax`. Writing uses AES-256 (revision 6, ISO 32000-2 §7.6.4) with RustCrypto: see ADR 0007.

**DOCX → PDF (M4).**
- Style resolution follows ECMA-376 order: document defaults → table → numbering → paragraph chain → character → direct formatting.
- Line breaking uses Knuth–Plass for justified text and greedy breaking otherwise.
- Shaping uses `rustybuzz`.
- Fonts are subset with `subsetter` and embedded as CIDFontType2 with a ToUnicode map, so text stays selectable.
- Metric-compatible open fonts (Carlito, Caladea, Liberation) keep line and page breaks close to Word.

**PDF → DOCX (M5).**
- Text runs are grouped into lines by baseline clustering.
- Reading order comes from recursive XY-cut.
- Paragraphs are detected from spacing and indentation, headings from relative font size and weight, and lists from markers plus hanging indents.
- Tables come from ruling lines and column alignment.
- Scanned documents without a text layer are reported; OCR is out of scope.

## Known limitations

- Merge and split don't carry bookmarks or form fields across documents yet. Single-document operations keep them; links to pages left out become null.
- Text stamps (page numbers, watermark) use the standard Helvetica font, so characters outside Latin-1 aren't supported until M4 adds font embedding.
- Legacy `.doc` (pre-2007 binary) isn't supported.
