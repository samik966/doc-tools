# 0015. Compress PDF: More options

- Status: accepted
- Date: 2026-12-24

## Context

ADR 0014 gives three levels. Some files need a value between or beyond them: a scan read only on screen, a brochure going to a print shop, a document printed on a black-and-white printer. Other tools offer a resolution, a quality and grayscale beside their levels.

## Decision

More options, closed to begin with, holds:

- **Picture resolution**: 72, 96, 150, 220 or 300 pixels per inch of the size a picture is shown at. A list, not a number field: values outside it gain nothing (below 72 is blurred on any screen; above 300 is past print).
- **Picture quality**: a native range input, 30–95% in steps of 5. Below 30% JPEG blocks show at any size; above 95% the file grows with no visible gain.
- **Pictures in black and white.** Colour pictures are re-encoded in gray by Rec. 601 luma, the weights of JPEG's own YCbCr, so brightness is kept. It is applied to the pixels, not with a canvas `filter`, which not every browser's `OffscreenCanvas` supports. A picture whose colour was taken out is kept whatever its size, without ADR 0012's 10% minimum saving: the user asked for no colour. The file as a whole is still kept only if smaller, so a file of colour pictures already stored below the chosen quality can come back as the original; the result says its pictures changed but the file didn't get smaller. The result counts pictures turned black and white apart from those made smaller. Light's rule of leaving pictures at their shown size alone (ADR 0014) gives way to it. A picture without colour follows the level as if black and white were off: a DeviceGray JPEG (the engine reports a JPEG's colour space) is not decoded for it, and an RGB picture whose channels are nowhere more than 4 apart counts as having none. Turning gray holds one more RGBA copy, so such a picture counts twice against the worker's in-flight pixel limit (ADR 0012).
- **Keep pictures exactly** (ADR 0014) turns the three above off.

The levels set resolution and quality; changing either by hand shows the level with both values, or none. Try Strong is offered only when Strong asks for no more resolution and quality than chosen, so it can only be smaller.

Text and drawings keep their colours. Making them gray means rewriting colour operators in every content stream, form and pattern, across colour spaces; a mistake there changes what a page says, where a picture's colour only changes how it looks.

## Consequences

- The PDF engine reports a JPEG in DeviceGray as its own source; the worker re-encodes pictures as before, with a `gray` flag.
- A picture turned gray is stored as a three-channel JPEG whose channels are equal: browsers encode no one-channel JPEG. It is still smaller, since JPEG's chroma channels are then flat: `tests/fixtures/photos.pdf` at Recommended is 34 KB in gray, 36 KB in colour.
- `Range` is a new shared component.
