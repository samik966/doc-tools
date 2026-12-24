# 0014. Compress PDF presets

- Status: accepted
- Date: 2026-12-24

## Context
Compress PDF opened on lossless compression (ADR 0004), which leaves pictures as they are. Most PDFs that people want smaller are large because of their pictures, so the default often returned the file unchanged, with no word on why. Other compressors (iLovePDF, Adobe, Smallpdf, PDF24) offer two or three levels, with a middle one chosen, and re-compress pictures at every level.

## Decision
- **Three levels, all re-compressing pictures** (ADR 0012), Recommended chosen to begin with:

| Level | Pixels per inch shown | JPEG quality | Use |
|---|---|---|---|
| Light | 220 | 0.85 | Sharp in print; only pictures stored far above their shown size shrink |
| Recommended | 150 | 0.8 | ADR 0012's Good quality: sharp on screen and printed at home |
| Strong | 96 | 0.6 | ADR 0012's Smallest: email and upload limits |

- **Lossless stays**, as "Keep pictures exactly" under More options.
- **The result says why.** The PDF worker returns how many pictures it could re-encode and how many it replaced. The tool says how many were made smaller, or why the file didn't shrink: no pictures it can re-encode, pictures already at that size and quality, or a structure already packed tightly.
- **Try Strong** follows a result at Light or Recommended when the file has pictures the engine can re-encode, and runs again at Strong.

## Consequences
- No engine change; the counts come from the worker's existing picture list.
- On `tests/fixtures/photos.pdf` (172 KB): Light 49 KB, Recommended 36 KB, Strong 29 KB.
- Pictures the engine leaves as they are (CMYK, masks, JPEG 2000 and others, ADR 0012) are not counted, so "no pictures this tool can shrink" can describe a file full of such pictures.
