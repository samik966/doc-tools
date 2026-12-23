# 0004. Deflate with the browser's CompressionStream, not in the wasm

- Status: accepted
- Date: 2026-12-19

## Context
Lossless compression (and images → PDF) must Flate-encode data. hayro-syntax links only miniz_oxide's inflate, and pdf-writer writes data as given, so the engine has no deflate encoder. The engine is synchronous and can't await a browser API in the middle of writing.

## Options (measured, wasm32, opt-level z + LTO, wasm-opt -Oz, gzip -9)
| Option | Wasm cost | Notes |
|---|---:|---|
| miniz_oxide deflate (already a transitive dependency) | +8.7 KB | One synchronous call; slower than native zlib; level selectable |
| `CompressionStream('deflate')` in the worker | 0 KB | Native zlib, faster; level fixed by the browser; needs a two-step engine API |
| zlib-rs | larger than miniz | Faster in wasm, uses unsafe |

## Decision
`CompressionStream`. The engine works in two steps:
1. It returns the data to deflate (`compress_prepare`, or decoded samples for images).
2. The worker deflates that data with `CompressionStream('deflate')` (zlib), and the engine assembles the result (`compress_finish`), keeping each deflated copy only where it is smaller.

## Consequences
- The engine API for compression is two calls, with the rewritten document passed back between them. Both steps are deterministic, so no engine state lives across calls.
- The browser's default level is close to level 9 in practice: within about 1% of `qpdf --compression-level=9` on the test documents.
- Rust unit tests can't use a real encoder. They use zlib stored blocks, which are valid `/FlateDecode` data. Real deflate is covered by the e2e tests.

Lossy picture compression, which re-encodes pictures as JPEG before these steps, is in ADR 0012.
