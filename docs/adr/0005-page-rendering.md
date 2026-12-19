# 0005. Render pages with hayro in a separate wasm engine

- Status: accepted
- Date: 2026-12-19

## Context
PDF → image, page thumbnails and a visual page organizer all need a rasteriser. Browsers expose none. The renderer is by far the largest piece of the product, so it must not slow down the tools that don't use it.

## Options
Measured in Chromium, 144 dpi, 8 pages from the fixtures and pdf.js's test set (tracemonkey, TAMReview, alphatrans). Accuracy is the share of pixels differing by more than 64 grey levels from poppler (`pdftoppm`).

| | hayro 0.10 (Rust → wasm) | pdf.js 6.5 |
|---|---|---|
| Download, gzip | 1.18 MB without, 1.41 MB with the standard 14 fonts; JBIG2 and JPEG 2000 decoders always included | 514 KB core; JBIG2, JPEG 2000 and fonts load on demand |
| Time per page, parse included | 2–53 ms | 73–122 ms |
| Accuracy | 0.19–3.34% | 0.14–3.28% |
| Where pixels are drawn | in the worker | parsed in a worker, painted on a main-thread canvas by default |
| Fit | same parser (hayro-syntax 0.10) and language as the engine | second engine in JS |

## Decision
hayro, as its own engine: `engine/crates/pdf-render` for the logic and `engine/wasm/render` for the bindings. It is downloaded only by tools that render, and the browser caches it.
- Built with the embedded standard fonts. Most PDFs that don't embed their fonts use the standard 14.
- Built without the embedded CJK CMaps (+340 KB). CJK text in fonts that rely on a predefined CMap may render incorrectly until that becomes a need.
- Pixels are encoded to PNG, JPEG or WebP in the worker with `OffscreenCanvas.convertToBlob`, so the wasm carries no image encoder.

## Consequences
- 2–5× faster per page than pdf.js, and nothing is drawn on the main thread.
- The render engine is the largest download: it has its own size budget, separate from the PDF engine.
- Engines are built one cargo invocation each. Built together, Cargo unifies features across the workspace, and the PDF engine would link hayro-syntax's image decoders.
- The render engine is compiled with WebAssembly SIMD (`engine/wasm/render/rustflags`): 1.27 MB gzip instead of 1.33 MB, and 20–37% faster per page. It needs Chrome 91, Firefox 89 or Safari 16.4; the PDF engine has no such requirement.
- Rendering grows the worker's wasm memory to the largest page drawn, and wasm memory never shrinks. The render worker is terminated after a minute idle.
- Thumbnails keep the document open in the worker and come back as transferred `ImageBitmap`s: no encoding. The client queues requests, newest first, two in flight, and drops those scrolled past before they start; it reopens the document once if the worker was replaced. Measured on 500 photo pages, scrolling to the end shows the last page after 1.7 s instead of 21.6 s.
- Only thumbnails within a few screens hold pixels. They are drawn on 2D canvases and the bitmap is closed: a `bitmaprenderer` canvas avoids that copy, but Chromium keeps its memory after release (+2.3 GB over 1,500 thumbnails, against +36 MB).
- Each render starts with an empty `RenderCache`: hayro ties the cache's lifetime to the parsed document, so sharing one across renders would need a self-referential struct. Fonts are parsed again per page; a shared cache is a later optimisation if profiling asks for it.
- hayro is younger than pdf.js. New fixture classes (scanned JBIG2 and JPEG 2000 pages, CJK) are added as they come up.
