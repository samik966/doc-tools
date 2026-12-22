# 0012. Lossy picture compression with the browser's JPEG encoder

- Status: accepted
- Date: 2026-12-22

## Context
Lossless compression (ADR 0004) leaves pictures as they are, yet in most large PDFs pictures are most of the bytes: photos pasted at camera resolution and shown a few inches wide, screenshots stored with Flate. Compress PDF should offer a smaller file at a quality the user picks, without touching text, fonts or drawings, and without a JPEG encoder in the engine.

## Options
| Option | Engine cost (gzip) | Notes |
|---|---|---|
| JPEG encoder crate in the PDF engine (`jpeg-encoder`) plus a resampler | Not measured: both on top of the cost below | Synchronous; a second encoder beside the browser's |
| Browser: `createImageBitmap` scales, `OffscreenCanvas.convertToBlob` encodes | 9.7 KB: finding pictures, reading samples, writing replacements | Native code; asynchronous, so the engine works in steps around it |
| Re-encode as WebP or JPEG 2000 | — | PDF has no WebP filter; no browser encodes JPEG 2000 |

## Decision
The engine finds the pictures and writes them back; the browser scales and encodes them, in the PDF worker.

- **Which pictures.** Gray and RGB pictures of 8 bits per component, stored as JPEG or behind byte-packing filters, at least 16 KB, drawn by page content. Left as they are: CMYK, palette, Lab and spot-colour pictures (the browser encodes only RGB), 1-bit and fax pictures, JPEG 2000, stencil and colour-key masks, inverted `Decode` arrays, and pictures used only in patterns or annotations.
- **What size.** The page content is scanned for `q`, `Q`, `cm` and `Do`, through forms, to find the largest size each picture is drawn at. The target keeps the picture's shape and gives the larger drawn side the level's resolution, never more pixels than stored.
- **Levels.** Good quality: 150 pixels per inch, JPEG quality 0.8, sharp on screen and printed at home. Smallest: 96 pixels per inch, quality 0.6, for email and upload limits.
- **Pixels as the PDF shows them.** JPEGs are decoded without EXIF orientation or colour-profile conversion, since PDF viewers apply neither; a decode whose size differs from the picture's is discarded.
- **Replace only if worth it.** The new JPEG must be at least 10% smaller than the stored data. A replaced picture keeps its other entries (soft mask, intent, metadata, optional content); a gray one becomes DeviceRGB, since the browser writes three components.
- **Steps.** A `Pictures` object holds the open document; the worker reads one picture at a time, encodes it, and passes the JPEGs to `Pictures.prepare`, which rewrites the document with them and continues as lossless compression. The document is copied into wasm once.
- **Scanner.** The page content is read with the importer's own tokenizer, not hayro-syntax's content parser, which would add 13.7 KB uncompressed for four operators.

## Consequences
- The PDF engine grows by 9.7 KB gzip (161.6 to 171.3 KB); its budget moves from 164 to 174 KB (178,000 bytes).
- Encoder quality and speed are the browser's: the same file can give slightly different bytes in Chrome, Firefox and Safari.
- Measured on `tests/fixtures/photos.pdf` (172 KB) and ten 3000 × 2000 photos (7.6 MB), PSNR of the pictures rendered at 150 dpi against the original:

| File | Lossless | Good quality | Smallest |
|---|---|---|---|
| `photos.pdf` | 172 KB | 36 KB, 45.6 dB | 29 KB, 43.1 dB |
| ten photos | 7.6 MB | 615 KB in 0.8 s, 41.1 dB | 80 KB in 0.6 s, 38.7 dB |
