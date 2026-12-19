# 0006. Convert images with the browser's codecs

- Status: accepted
- Date: 2026-12-19

## Context
Image conversion re-encodes images as PNG, JPEG or WebP. Browsers already decode every common format (JPEG, PNG, GIF, WebP, AVIF, BMP, ICO; HEIC in Safari) and encode PNG, JPEG and WebP, natively and with hardware help where available.

## Options
| | Browser codecs | WASM codecs (mozjpeg, oxipng, libwebp) |
|---|---|---|
| Download | none | 150–400 KB gzip per codec |
| Speed | native | 1.5–3× slower than native |
| Output size | standard encoders | 5–15% smaller JPEG, smaller PNG |
| Decode coverage | whatever the browser decodes | only the bundled decoders |

## Decision
Browser codecs. `createImageBitmap` decodes, applying EXIF orientation and converting to sRGB; `OffscreenCanvas.convertToBlob` encodes. Both run in a worker (`web/src/engines/image`), which has no WASM module. The encoder helper is shared with the render engine (`platform/image-encode.ts`).

## Consequences
- The tool costs only its own JS: no new dependency or download.
- Re-encoding drops metadata (EXIF, GPS, camera data), which suits a privacy tool. It is stated in the tool.
- JPEG has no alpha, so transparency is flattened onto white. Animated images keep their first frame.
- HEIC opens only where the browser decodes it (Safari). Others report the file as unreadable.
- Smaller-than-native output, from WASM encoders, belongs to lossy recompression (M6) and gets its own decision there.
