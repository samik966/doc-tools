# 0018. PNG colour reduction

- Status: accepted
- Date: 2026-12-24

## Context
Compress Images (ADR 0017) kept a PNG at its size lossless: the browser's PNG encoder has no options, so re-encoding a screenshot or drawing saved nothing. Tools such as TinyPNG make PNGs 50–80% smaller by storing them with a palette of at most 256 colours, dithered so the loss doesn't show. The usual library, libimagequant, is GPL-3.0 (or commercial), which this MIT project can't ship.

## Options
1. **Browser only.** Draw on a canvas and pick a palette in JavaScript. Canvas pixels are premultiplied (translucent pixels lose precision), 16-bit channels drop to 8, colour profiles are converted, and the per-pixel loops run slowest in JS.
2. **libimagequant in WASM.** Best-known quality, but GPL-3.0.
3. **Own Rust crate in WASM** (`png-reduce`): PNG decoder, quantiser, dithering and indexed PNG writer, on the `miniz_oxide` the engines already use. 55.7 KB gzip, fetched the first time a PNG is compressed.

## Decision
Option 3. The image engine keeps the browser's codecs for everything else and gains one WASM module, `image`, used only for PNG.

- **Exact palette first.** An image with at most 256 distinct colours (fully transparent pixels count as one) is stored with a palette and every pixel kept. Light allows only this.
- **Reduction below 85% quality** (Recommended, Strong, or a lower quality of one's own): median cut over the colour histogram, then k-means, in premultiplied RGBA weighted towards green. Past 2¹⁸ colours the histogram rounds red, green and blue (never alpha, so opaque stays opaque) and each entry takes its pixels' mean colour. Fully transparent pixels keep an entry of their own, and opaque and translucent pixels never share a colour (in median cut, k-means and remapping), so an opaque pixel stays opaque beside soft edges. Remapping uses Floyd–Steinberg dithering in a serpentine scan, passing on 85% of each error and capping its size, which removes the speckles a full error throws into smooth gradients.
- **A quality gate.** The mean squared error over visible pixels before dithering, counting the spread of pixels within rounded histogram entries, must stay under a limit that tightens with quality. Calibrated on samples: a detailed photo (hard to tell from its original at 256 colours) passes at 75%; a smooth gradient over varying transparency, visibly banded, passes only at 60%; screenshots and drawings are far below both. An image that fails is kept lossless, and the result says why.
- **Decoded in Rust, not on a canvas,** when the size is kept: exact samples, straight alpha, colour profile, gamma and pixel size chunks written back unchanged. A scaled PNG, or one turned by Exif, is reduced from the canvas it is drawn on.
- **Never larger.** The palette PNG replaces the original only when smaller than the original without its metadata.
- **Output.** Palette ordered translucent-first (a short `tRNS`), then by use; the smallest bit depth that holds it; no row filters; zlib level 9, or 6 above 4 MP (half the time for under 2% in size).
- **Speed over size for this crate**: `opt-level = 3` for `png-reduce` alone, 40% faster than `"z"` for 4 KB gzip. In V8 a 13 MP screenshot takes about 0.6 s and a 6 MP photo 1.6 s.

## Consequences
- Screenshots and drawings shrink by about half or more (measured: 52–60%); photos stored as PNG by 25–45% where they pass the gate.
- Reduction stops at 40 MP (16 MP on devices with 4 GB or less, or when the device's memory is unknown). Decoding may hold 9 bytes a pixel: the inflated rows (inflated in place across the IDAT chunks, with no joined copy), the RGBA copy and the indices; a 16-bit image therefore gets fewer pixels. WASM memory is only returned when the worker closes after a minute idle. Larger PNGs are kept lossless. A trap (out of memory) ends the worker: a batch on several workers goes on with one, afresh (ADR 0027), and on one worker the image is listed as failed, short of memory; a module that can't be downloaded (offline before it was ever stored) leaves PNGs as they were before this ADR, and is tried again next time.
- Animated PNGs and those with an unknown critical chunk are left to the existing paths. A grey PNG with a colour profile is kept: a grey profile can't describe palette colours.
- The gate is a mean: an image with a small, smooth area in a busy one can pass with that area slightly grainy.
