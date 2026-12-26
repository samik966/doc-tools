# 0026. The Fill & Sign page

- Status: accepted
- Date: 2026-12-26

## Context
The engine fills forms (ADR 0024) and places marks on pages (ADR 0025). The page has to let people do both on the document itself, on a phone as well as a desktop, and save a result that matches what they saw.

## Decision
- **The document is the workspace.** Pages are drawn full width by the render engine, each loaded near the viewport and released far from it, as thumbnails are. Each page is a CSS size container whose `--pt` is one point of the page, so form boxes and marks are laid out in page points and scale with the page.
- **Form boxes on the fields.** `form_fields` gives each widget's box as the page is displayed (turned by `/Rotate`, cut to the crop box, scaled by `/UserUnit`), in points from the top-left, the same space marks use, so the page needs no page geometry of its own. Text, choice, check box and radio fields get native inputs over their widgets. A signature field gets a "Sign here" button that fits the signature picture into its box; the field itself stays empty, as the file can't be signed digitally here.
- **Marks.** A bar above the pages adds text, today's date (written as the browser's locale writes it), a tick, a cross or the signature, in the middle of the page most in view, moved down off marks it would cover. Marks are dragged with pointer events (so touch, pen and mouse alike), nudged with the arrow keys (Shift for 10 points) and removed with Delete; a new mark takes the focus (a frame later, so one added from the signature dialog gets it once the dialog has closed). Text is edited in place, as a `contenteditable` span laid out in Arial or Liberation Sans at `line-height: normal`, the metrics the engine places text by, so the preview and the saved text line up. A selected mark shows its tools (size, ink, remove) above it, kept inside the page. In a narrow column (phones, small windows; a container query on the column) the bar shows icons alone, named for assistive technology.
- **Signatures.** Drawn on a canvas, smoothed with quadratic curves through the midpoints of pointer samples (coalesced events, pen pressure for width), cropped to the strokes and exported as a PNG with transparency; or a picture chosen from the device. They stay in memory for the visit only, and one signature placed several times is embedded once.
- **Saving.** Changed field values (and locking) go through `fill_form` first, then the marks through `place_marks` on its result, with text that needs shaping shaped first (ADR 0021). Saving never changes the page's state, so a result can be saved again after more edits.
- **Shared code.** Opening a document for the life of a page moved from the page organizer into `hooks/useOpenDocument`, which takes the engine's open function, as shared hooks don't import engines.

## Consequences
- Marks can be moved until the PDF is saved; in the saved file they are part of the pages.
- A digitally signed PDF loses its signature when saved; the page says so first.
- Marks are page content, and annotations draw above it: unless the answers are locked, a form field's own appearance (a filled background, say) can cover a mark placed over it. A signature placed in a signature field is drawn over an empty field; that field stays in the file, unsigned.
- The tool's chunk is about 7 KB gzip; no dependency is added.
