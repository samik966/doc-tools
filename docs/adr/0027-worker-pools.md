# 0027. Worker pools for batches of images and pages

- Status: accepted
- Date: 2026-12-26

## Context
Each engine ran in one worker, so a batch used one core. Measured on four cores, 59 photos of 12 MP took 72 s to convert to WebP and 8.6 s to compress, and turning a 5100-page PDF into PNG images took 113 s. The items are independent: one image, or one page, at a time. A spike encoding 8 photos in 1 to 4 workers scaled almost linearly (WebP 7.8 s to 2.1 s, JPEG 1.2 s to 0.41 s): the browser's encoders run on the worker's thread.

## Decision
- **`platform/pool.ts`.** `poolSize()` is one worker per core less one for the page, at most four (two where the browser doesn't say). `slotsWithin(bytes)` lowers that to what fits the memory a batch's workers may spend at once (`batchMemory()`: 1 GB on computers, 320 MB on small devices, as ADR 0013 tells them apart), given what each worker needs; always at least one. `inPool(items, slots, work, call)` hands the items out to that many slots, keeps their order, counts progress per item, and stops handing out items on the first error or an abort. Each slot uses its own worker client; aborting ends each worker under way, as for one worker.
- **Image engine.** The worker answers for one image (`convertOne`, `compressOne`) and writes the ZIP (`zip`). The client runs a batch over the workers that the largest image allows, its size read from the headers one file at a time (an unreadable size counts as the largest allowed): 8 bytes a pixel to convert (a decoded bitmap and a canvas), 20 to compress (also a scaled copy, and PNG's pixels and quantiser in wasm memory); and the file's bytes, twice for compressing, where an animation or PNG is kept without its metadata. Twelve-megapixel photos get every worker; a 60-megapixel one on a phone gets one, as before. Naming, the list of images that failed and the rule that a batch fails only when every image does moved from the worker to the client (`compressResult`).
- **Render engine.** A document's pages are spread over the thumbnail worker and up to `poolSize() - 1` more. Each worker opens its own copy of the file (`open`, sent by reference) and renders single pages (`image`); the first writes the ZIP. Each worker holds a copy and the renderer's caches (measured at about three times the file), and the largest page chosen twice over at the chosen resolution, so the first worker opens the document, its page sizes give the pages' pixels, and the others are what fits `batchMemory()`: on a computer three for 100 MB, one from about 170 MB up or for very large pages, as before; on a small device one for large files.
- A batch's calls don't end their worker for its memory (worker-rpc's `keep`), which would restart a worker and its wasm after nearly every large PNG. Once the batch is over, the workers that asked are ended (`release`; for rendering, closing the document does it), and every pool worker ends after a minute idle, as the single workers did.
- If a render worker is lost during a batch (out of memory, the estimate being low for that file), the pages are rendered again on one worker, as before the pool.

## Consequences
- Measured on four cores: converting 59 photos to WebP 72 s → 25 s, compressing them 8.6 s → 3.3 s, a 5100-page PDF to PNG 113 s → 47 s, 59 photo pages to PNG 14.7 s → 6.2 s.
- Peak memory grows with the workers: 330 → 500 MB for the 59 photos, about 0.5 → 1 GB for the 100 MB photo PDF. Large files, images or pages, and small devices, get one worker and keep their old peak.
- Tools that write one PDF (merge, compress and the like) work on one document as a whole and stay on one worker.
