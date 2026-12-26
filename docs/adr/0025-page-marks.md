# 0025. Placing text, ticks and signatures on pages

- Status: accepted
- Date: 2026-12-26

## Context
Most PDFs people sign have no form: a contract, a letter, a scanned page. The Fill & Sign tool must let them put text (a name, a date), ticks, crosses and a signature picture anywhere on any page, and the result must look the same in every viewer and printer.

## Options
1. **Annotations** (FreeText, Ink, Stamp, §12.5.6). Movable after saving, but each viewer draws them its own way, some printers drop them, and a FreeText annotation's appearance would still have to be written.
2. **Form fields** added to the document. Editable, but a signature picture isn't a field value, and the form machinery is far more than the task needs.
3. **Page content**, drawn in an overlay as stamps are (ADR 0020). Looks the same everywhere and prints; marks can't be moved once saved, which is what signing a paper page means too.

## Decision
Option 3. `place_marks` takes a list of marks, each on a page, in a rectangle in points from the page's displayed top-left corner (what a viewer shows, whatever the page's `/Rotate`, crop box or `/UserUnit`), with an RGB colour:

- **Text**: at the rectangle's top-left, at a size in points, lines split at `\n`. The first baseline is 0.9216 × size below the top (the ascent, below half the line gap, which CSS splits above and below a line) and lines are 1.15 × size apart: the metrics of Arial and Liberation Sans, so a page previewing the mark as a CSS box in either font at `line-height: normal` matches the result. Fonts are the stamp fonts: Helvetica when WinAnsi can encode all the marks' text, else the bundled Liberation Sans subset (ADR 0020), else text shaped by the shape engine (ADR 0021), one line per entry, every text mark's lines in mark order.
- **Check** and **cross**: stroked paths filling the rectangle, a line an eighth of its shorter side wide, with round ends.
- **Picture**: one of a list of pictures, stretched to the rectangle; marks sharing a picture (a signature on every page) embed it once. Pictures are embedded as Images to PDF embeds them (JPEG and PNG as they are, other images decoded by the browser into samples with an alpha channel), so a signature drawn on a canvas keeps its transparency, and a photo keeps its EXIF orientation.

Each marked page gets one Form XObject overlay holding all its marks, in order. The rest of the document is copied as for stamps: bookmarks, forms and other catalog entries stay, and a PDF/A claim is dropped, as Helvetica isn't embedded.

## Consequences
- Marks are part of the pages: they can't be moved or removed once saved. The page keeps marks editable until then.
- The page previews marks in HTML over the rendered page; the text metrics above keep the preview and the result in step.
- PDF engine: +5.2 KB gzip (238.3 to 243.5 KB by `build-engine.sh`); budget 248,000 to 252,000 bytes.
