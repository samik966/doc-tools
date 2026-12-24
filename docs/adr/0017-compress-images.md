# 0017. Compress Images

- Status: accepted
- Date: 2026-12-24

## Context

Photos from phones are 3–6 MB at 12 megapixels and quality 90–95, with location, camera and time in their Exif. They are sent by mail, chat and upload forms with size limits. Other tools offer levels, a quality, a largest size and an output format, and remove metadata. ADR 0006 keeps image work on the browser's own decoders and encoders.

## Decision

A tool in the Optimize group, on the image engine's worker (ADR 0006), with no new download:

- **Levels.** Light: quality 85%, full size. Recommended: 75%, scaled to 2560 px on the longest side, sharp on any screen up to 1440p at full width. Strong: 60%, 1600 px, for mail and chat. Scaling is `createImageBitmap` with `resizeQuality: 'high'`; images are never enlarged.
- **More options**: largest side (keep, 3840, 2560, 1920, 1600, 1280), quality (30–95%) and format (keep, JPEG, WebP). Keep leaves JPEG, PNG and WebP in their format and turns any other the browser decodes (GIF, AVIF, HEIC where supported) into JPEG. JPEG has no transparency, so it is drawn over white.
- **Never larger.** When the format and size are unchanged, the original without its metadata is kept if it is no larger than the re-encoded image. Re-encoding an image already stored at or below the chosen quality only loses detail. PNG is lossless in the browser's encoder, so without scaling a PNG is mostly kept; colour reduction for PNG is separate work.
- **Metadata** is removed in both cases. Re-encoding writes none. A kept original is stripped without decoding (`platform/image-metadata.ts`): JPEG keeps JFIF, its ICC profile and Adobe (APP14, which says how CMYK is stored), and drops other APPn segments (Exif, XMP, IPTC, maker notes) and comments; a non-default orientation is written back as a 34-byte Exif with only that field, so the photo stays upright. WebP drops its XMP and EXIF chunks the same way, keeping a non-default orientation as the only Exif field, with the VP8X flags and RIFF size rewritten. PNG drops tEXt, zTXt, iTXt and tIME. A PNG with eXIf is re-encoded instead: some browsers turn a PNG by it, so it can't simply be dropped.
- **Batches.** Images are done one at a time, so the size limit is per image (ADR 0011). Several come back as a ZIP, with each image's result listed and shown in the before and after view.
- **Before and after**: the two images stacked, the compressed one clipped from a line set by a native range input laid over them, so a pointer, a finger and the arrow keys all move it.

## Consequences

- Results depend on the browser's encoders: Chromium's and Firefox's JPEG and WebP differ by a few percent at the same quality.
- A PNG with eXIf is the only kept-format image that can come back larger; the result says so.
- The orientation is applied when decoding, so a scaled or re-encoded photo is stored upright with no orientation field.
