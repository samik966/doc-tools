# 0012. Lossy picture compression with the browser's JPEG encoder

- Status: accepted; levels superseded by ADR 0014
- Date: 2026-12-22

## Context
Lossless compression (ADR 0004) leaves pictures as they are, yet in most large PDFs pictures are most of the bytes: photos pasted at camera resolution and shown a few inches wide, screenshots stored with Flate. Compress PDF should offer a smaller file at a quality the user picks, without touching text, fonts or drawings, and without a JPEG encoder in the engine.

## Options
| Option | Engine cost (gzip) | Notes |
|---|---|---|
| JPEG encoder crate in the PDF engine (`jpeg-encoder`) plus a resampler | Not measured: both on top of the cost below | Synchronous; a second encoder beside the browser's |
| Browser: `createImageBitmap` scales, `OffscreenCanvas.convertToBlob` encodes | 11.7 KB: finding pictures, reading samples, writing replacements | Native code; asynchronous, so the engine works in steps around it |
| Re-encode as WebP or JPEG 2000 | — | PDF has no WebP filter; no browser encodes JPEG 2000 |

## Decision
The engine finds the pictures and writes them back; the browser scales and encodes them, in the PDF worker.

- **Which pictures.** RGB pictures (device, calibrated or ICC-based) and DeviceGray pictures, 8 bits per component, stored as JPEG without `DecodeParms` or behind byte-packing filters, at least 16 KB, drawn by page content.
- **Left as they are:** CMYK, palette, Lab and spot-colour pictures (the browser encodes only RGB); calibrated and ICC-based gray, which has no RGB equal; 1-bit and fax pictures, JPEG 2000; stencil and colour-key masks; any `Decode` array; pictures whose soft mask has `Matte`, which ties the two together (11.6.5.3); and pictures that are another picture's mask.
- **Measured uses only.** The page content is scanned for `q`, `Q`, `cm` and `Do`, through forms and in `UserUnit`s, to find the largest size each picture is drawn at. A picture also reachable from a pattern, a Type 3 font, a soft-mask group or an annotation appearance is drawn at sizes the scan doesn't measure, so it is left as it is. If a limit cuts the scan short (16 million tokens, forms nested 8 deep), no picture is replaced.
- **What size.** The target keeps the picture's shape and gives the larger drawn side the level's resolution, never more pixels than stored.
- **Levels**, chosen by the feature: Good quality, 150 pixels per inch at JPEG quality 0.8, is sharp on screen and printed at home. Smallest, 96 pixels per inch at quality 0.6, is for email and upload limits.
- **Pixels as the PDF shows them.** Before decoding, a JPEG's Exif and ICC profile segments are turned into APP15 segments, which decoders skip. No browser then applies an EXIF orientation or converts from the embedded profile, both of which PDF viewers ignore. A decode whose size differs from the picture's is discarded.
- **Replace only if worth it.** The new JPEG must be at least 10% smaller than the stored data.
- **What the replacement keeps.** Its other entries stay (soft mask, intent, metadata, optional content); `DL` and `ID`, which describe the old data, go. The engine checks that each JPEG's frame header has three components of the size given.
- **DeviceGray becomes DeviceRGB**, since the browser writes three components. In print, a DeviceGray picture prints on the black plate alone, while the DeviceRGB one may print in four colours.
- **Steps.** A `Pictures` object holds the open document. The worker reads the pictures in turn and encodes them: two JPEG pictures at a time, holding at most 50 megapixels between them; sample pictures, large once inflated, one at a time. Deflated samples are inflated into a buffer of their exact size. `Pictures.prepare` takes the JPEGs, rewrites the document with them and continues as lossless compression. The document is copied into wasm once.
- **Reduced decoding.** Where the browser has `ImageDecoder`, a JPEG is decoded at the smallest scale the format offers (eighths of the full size) that still covers the target, then scaled down from there. A decode of another size, or a browser without `ImageDecoder`, falls back to a full decode with `createImageBitmap`; a decoder that ignores the requested size gives the full decode itself.
- **Scanner.** The page content is read with the importer's own tokenizer, not hayro-syntax's content parser, which would add 13.7 KB uncompressed for four operators.

## Consequences
- The PDF engine grows by 11.7 KB gzip (161.6 to 173.3 KB); its budget moves from 168,000 to 180,000 bytes.
- Encoder quality and speed are the browser's: the same file can give slightly different bytes in Chrome, Firefox and Safari.
- Measured on `tests/fixtures/photos.pdf` (172 KB) and ten 3000 × 2000 photos (7.6 MB), PSNR of the pictures rendered at 150 dpi against the original:

| File | Lossless | Good quality | Smallest |
|---|---|---|---|
| `photos.pdf` | 172 KB | 36 KB, 45.6 dB | 29 KB, 43.1 dB |
| ten photos | 7.6 MB | 615 KB in 0.8 s, 41.1 dB | 80 KB in 0.6 s, 38.7 dB |

- With reduced decoding and two pictures at a time, the ten photos take 0.26 s at Good quality (681 KB) and 0.17 s at Smallest (75 KB), against the full-size originals scaled to the same size: 40.9 dB against 40.7 dB with a full decode, and 39.3 dB against 39.2 dB. Forty 12-megapixel photos (146 MB) take 2.3 s instead of 6.4 s, with a lower memory peak.
