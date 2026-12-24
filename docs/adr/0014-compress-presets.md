# 0014. Compress PDF presets

- Status: accepted
- Date: 2026-12-24

## Context
Compress PDF opened on lossless compression (ADR 0004), which leaves pictures as they are. Most PDFs that people want smaller are large because of their pictures, so the default often returned the file unchanged, with no word on why. Other compressors (iLovePDF, Adobe, Smallpdf, PDF24) offer two or three levels, with a middle one chosen, and re-compress pictures at every level.

## Decision
- **Three levels, all re-compressing pictures** (ADR 0012), Recommended chosen to begin with:

| Level | Pixels per inch shown | JPEG quality | Use |
|---|---|---|---|
| Light | 220 | 0.85 | Sharp in print; only pictures stored above their shown size are re-encoded |
| Recommended | 150 | 0.8 | ADR 0012's Good quality: sharp on screen and printed at home |
| Strong | 96 | 0.6 | ADR 0012's Smallest: email and upload limits |

- **Light leaves a picture at its shown size alone** (`shrinkOnly`), even where a JPEG would be smaller: no second JPEG generation, no JPEG ringing on a screenshot, and no decode for a picture that won't change. Recommended and Strong re-save such a picture when its JPEG is at least 10% smaller (ADR 0012).
- **Lossless stays**, as "Keep pictures exactly" under More options.
- **The result says why.** The PDF worker returns the pictures it looked at (read and encoded, or left at their shown size by Light), how many it replaced, how many this browser couldn't read or encode, and whether the engine could measure every page (`Pictures.complete`; if not, it lists no picture). The tool says how many were made smaller, or why the file didn't shrink: pages too complex to measure, pictures the browser couldn't read, no pictures it can re-encode, pictures already at that size and quality, pictures smaller but the file not, or a structure already packed tightly.
- **Try Strong** follows a result at Light or Recommended when pictures were looked at, and runs again at Strong.

## Consequences
- The PDF engine gains `Pictures.complete`; the counts come from the worker's picture list.
- On `tests/fixtures/photos.pdf` (172 KB): Light 140 KB (one of three pictures stored above its shown size), Recommended 36 KB, Strong 29 KB.
- The picture pass now runs by default, with ADR 0012's bounds: two JPEGs decoding at once within 50 megapixels (up to about 200 MB of RGBA where `ImageDecoder` is missing), and one sample picture of at most 24 megapixels (about 260 MB at its peak across wasm, the RGBA copy and the bitmap). Wasm memory left past 128 MB is returned by recycling the worker (ADR 0013).
- Peak memory of the page's processes in Chromium, on two 242 MB PDFs of 56 photos of 3000 × 2000: one drawn at 300 dpi (scanned pages, scaled down), one at 72 dpi (pictures at their shown size, decoded in full). The picture pass needs no more than the lossless rewrite that ADR 0013's 250 MB limit was measured with, so the limit stands:

| File | Lossless | Recommended | Strong |
|---|---|---|---|
| 300 dpi | 1,527 MB, 1.9 s, 231 MB out | 1,196 MB, 4.4 s, 21 MB out | 755 MB, 3.4 s, 2.3 MB out |
| 72 dpi | 1,547 MB, 2.4 s, 231 MB out | 1,564 MB, 11.0 s, 127 MB out | 1,216 MB, 10.4 s, 82 MB out |

  Counting the GPU and utility processes too, the 72 dpi file peaks at 1,759 MB lossless and 1,737 MB at Recommended.
- Pictures the engine leaves as they are (CMYK, masks, JPEG 2000 and others, ADR 0012) are not counted, so "no pictures this tool can shrink" can describe a file full of such pictures.
