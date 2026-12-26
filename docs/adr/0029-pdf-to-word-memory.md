# 0029. PDF to Word: lists sized to their content, the document streamed

- Status: accepted
- Date: 2026-12-26

## Context
Converting a 1.3 MB, 5100-page PDF of tables to Word peaked at 1465 MB in the tab. A heap profile of the engine (841 MB at its peak, natively) showed most of it was room that growing lists keep but don't use, and copies of the document's XML:

- Each table cell's paragraphs and lines, and each paragraph's runs, sat in lists with room for four (Rust's first growth), though most cells hold one: 309 MB, 104 MB and 78 MB. A table's cells were collected in place of its larger draft's, keeping the draft's size.
- Each page's characters, held until the document is rebuilt, kept the room their lists grew into: 137 MB.
- `word/document.xml`, 214 MB, was written into one string that grew by doubling (305 MB at its peak, more while being copied) and then copied whole into JavaScript to be deflated.

## Decision
- Lists held for the rest of the conversion give back their spare room once built: each page's text (`PageText::shrink`), each cell's lines and paragraphs, each paragraph's runs, and each table's cells.
- `word/document.xml` is written a piece at a time (`write::Document::next`): whole blocks, until about 1 MB. `pdf_docx::start` reads and rebuilds the PDF; `Conversion::document` gives the next piece and `Conversion::parts` the other parts once it is done. `convert` puts the pieces together, as before, for tests and native use.
- The worker deflates the pieces as they come (`deflatePieces` in `platform/zip.ts`: a `CompressionStream`, with a running CRC-32), asking for the next once the compressor has taken one, and zips that entry as it is. Neither side holds the document's XML whole.
- The open PDF is no longer held while the document is written: only the pictures read and the links are kept.

## Consequences
- On the 5100-page PDF: the engine's native peak 841 → 365 MB, the tab's 1465 → 685 MB, at about the same speed (6.5–8.7 s against 7.3 s, both noisy). The peak is now while the pages are rebuilt, with every page's characters held (about 100 MB here); streaming the reflow page by page would lower it further, at the cost of its cross-page steps (headers and footers, paragraphs and lists that run on).
- Smaller documents are unchanged: 102 pages of tables 210 → 192 MB, 30 pages of text about 195 MB.
- The pieces end on block boundaries, so the document is byte for byte what one string would hold (tested).
