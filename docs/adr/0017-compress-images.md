# 0017. Compress Images

- Status: accepted
- Date: 2026-12-24

## Context

Photos from phones are 3–6 MB at 12 megapixels and quality 90–95, with location, camera and time in their Exif. They are sent by mail, chat and upload forms with size limits. Other tools offer levels, a quality, a largest size and an output format, and remove metadata. ADR 0006 keeps image work on the browser's own decoders and encoders.

## Decision

A tool in the Optimize group, on the image engine's worker (ADR 0006), with no new download:

- **Levels.** Light: quality 85%, full size. Recommended: 75%, scaled to 2560 px on the longest side, sharp on any screen up to 1440p at full width. Strong: 60%, 1600 px, for mail and chat. Scaling is `createImageBitmap` with `resizeQuality: 'high'`, or drawing on a canvas where a browser ignores the resize options; images are never enlarged.
- **More options**: largest side (keep, 3840, 2560, 1920, 1600, 1280), quality (30–95%) and format (keep, JPEG, WebP). Keep leaves JPEG, PNG and WebP in their format and turns any other the browser decodes (GIF, AVIF, HEIC where supported) into JPEG. JPEG has no transparency, so it is drawn over white.
- **Never larger in its own format and size.** When neither changes, the original without its metadata is kept if it is no larger than the re-encoded image. A largest side or format the user chose is kept even if the file grows (an upload form's pixel limit counts more than bytes), and the result says so. A kept image's result says why: already compact, a PNG kept lossless, animated, or a format the browser can't save. With the format kept, an animated WebP or PNG is kept as it is, stripped, since decoding gives only its first frame; one that can't be stripped fails with a message pointing to JPEG, rather than coming back as a still frame; GIF to JPEG, and any animation in a chosen format, keeps the first frame, as the options say. An image the browser can decode but not encode (WebP in Safari) is kept, stripped, in its own format when not scaled; scaled, it fails with a message pointing to JPEG. Re-encoding an image already stored at or below the chosen quality only loses detail. With the format kept, a PNG that needs no scaling is kept, stripped, without decoding: drawing it on a canvas would drop 16-bit channels to 8 and convert its colour profile. Colour reduction for PNG is separate work.
- **Metadata** is removed in both cases. Re-encoding writes none. A kept original is stripped without decoding (`engines/image/metadata.ts`): Each format keeps a list of what draws the image and drops everything else. JPEG keeps JFIF's APP0 without its thumbnail (and no JFXX thumbnail), its ICC profile and Adobe (APP14, which says how CMYK is stored), and drops other APPn segments (Exif, XMP, IPTC, maker notes), comments and everything after End of Image, where phones append motion-photo video with its own location, secondary images and maker data; the scans are walked to find it. A non-default orientation is written back as a 34-byte Exif with only that field, after JFIF, so the photo stays upright. WebP keeps its image, alpha, ICC and animation chunks, and drops EXIF, XMP and any other chunk (C2PA provenance, private data), keeping a non-default orientation as the only Exif field, with the VP8X flags and RIFF size rewritten. PNG keeps its critical chunks and those for transparency, colour, pixel size, background and animation, and drops text, dates, provenance and private chunks. A PNG with eXIf is re-encoded instead: some browsers turn a PNG by it, so it can't simply be dropped.
- **Batches.** Images are done one at a time, so the size limit is per image (ADR 0011). Several come back as a ZIP, with each image's result listed and shown in the before and after view. An image that can't be opened is named, and the others are still done.
- **Memory.** The worker reads only the first 4 KB to find the format and animation (the browser's decoder reads the file itself); the whole file only to keep it, after encoding, or for an animated image, or a PNG whose chunks before its image data are longer than that. Every image is drawn on a 2D canvas, briefly a second copy of its pixels, not handed over with `bitmaprenderer`: Chromium keeps a `bitmaprenderer` canvas's memory after release (about 100 MB over 60 photos of 12 MP, against 2 MB drawn), and doesn't apply a turned photo's orientation there. Convert Images had both faults for PNG and WebP and shares the fix.
- **Before and after**: the two images stacked, the compressed one clipped from a line set by a native range input laid over them, so a pointer, a finger and the arrow keys all move it.

## Consequences

- Results depend on the browser's encoders: Chromium's and Firefox's JPEG and WebP differ by a few percent at the same quality.
- An image in its own format whose metadata can't be removed without decoding (a PNG with eXIf, a damaged file) is re-encoded and can come back larger; the result says so.
- The orientation is applied when decoding, so a scaled or re-encoded photo is stored upright with no orientation field. Chromium scales a turned bitmap upright: checked pixel for pixel against the unscaled image.
