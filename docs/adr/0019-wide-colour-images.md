# 0019. Keep wide colour in re-encoded images

- Status: accepted
- Date: 2026-12-24

## Context
Phones and Macs save photos and screenshots in Display P3, whose reds and greens reach past sRGB. Compress Images and Convert Images re-encode by drawing on a canvas, which was always sRGB, so those colours were clipped (ADR 0017). An image kept at its size keeps its profile already: metadata removal keeps colour profiles, and PNG colour reduction writes them back (ADR 0018).

## Options
1. **Keep sRGB.** Saturated colours stay clipped.
2. **A Display P3 canvas for every image.** sRGB images gain a P3 profile they don't need (about 540 bytes for JPEG), and their 8-bit colours are rounded once more in the wider space.
3. **A Display P3 canvas for images whose colours reach past sRGB**, read from the tags they carry. Measured in Chromium:
   - a P3 canvas keeps P3 colours through decoding, drawing and `createImageBitmap` scaling;
   - its `convertToBlob` writes a Display P3 profile into JPEG, PNG and WebP: 536 bytes in JPEG, a 295-byte iCCP chunk in PNG.

## Decision
Option 3.
- **Detection** (`engines/image/gamut.ts`) reads the first 512 KB:
  - an ICC profile from JPEG APP2 (all segments, in order), PNG iCCP (inflated with `DecompressionStream`), WebP ICCP, or HEIF and AVIF `colr` (`prof`/`rICC`);
  - or coded primaries from PNG cICP and HEIF/AVIF `nclx`. In PNG, cICP wins over iCCP, and an sRGB chunk means sRGB. In HEIF and AVIF the primary item's properties count (`pitm`, `ipma`), or any in the file when it has none of its own (a grid whose tiles carry them, as in iPhone photos); a profile wins over coded primaries, and unspecified primaries say nothing.
- **Wide** means:
  - for a profile, an RGB matrix profile whose primaries span a gamut over 1.1 times sRGB's in xy (Display P3 is about 1.36, Adobe RGB about 1.35);
  - for coded primaries, BT.2020, DCI-P3 or Display P3.
  - Profiles without primaries (lookup tables), grey profiles and damaged tags count as sRGB.
- **The canvas** for a wide image is `display-p3`, in both tools and in the scaling fallback. Wider gamuts (Adobe RGB, BT.2020) keep what fits in P3, the widest space canvases offer.
- **PNG colour reduction from a canvas** reads the P3 pixels, and the palette PNG carries the iCCP chunk from the browser's own PNG of that canvas, so a scaled P3 screenshot keeps both its palette and its colours. The canvas is therefore read before the browser encodes it. Without such a chunk (a browser that tags P3 otherwise), P3 pixels are not reduced.

## Consequences
- A P3 photo's re-encoded JPEG is about 540 bytes larger, for its profile; sRGB images are unchanged.
- Chromium and Safari have P3 canvases. Firefox, at the time of writing, doesn't, and draws on sRGB as before, so its results there are unchanged.
- A HEIF or AVIF whose `meta` box lies past the first 512 KB (after a large `mdat`, which the format allows but phones and encoders don't write) counts as sRGB.
- HDR images (PQ or HLG transfer) are drawn on the P3 canvas in standard dynamic range: canvases can't encode HDR.
