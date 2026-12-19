# 0001. Engines in Rust compiled to WebAssembly, UI in React + TypeScript

- Status: accepted
- Date: 2026-12-19

## Context
All processing must happen in the browser (no uploads), be fast, and produce real output (selectable text, not page images). The work is CPU-bound: parsing, encryption, font subsetting, text shaping, layout.

## Options
1. **TypeScript engines.** One language. Slower on CPU-bound loops, GC pauses. Complex-script shaping would need a 1.3 MB HarfBuzz-WASM anyway.
2. **Rust → WASM engines, TS UI.** Near-native speed, predictable memory, access to a mature typesetting ecosystem (pdf-writer, subsetter, ttf-parser, rustybuzz, hayro). Cost: a second toolchain, a WASM file per engine.
3. **Server-side processing.** Rejected: violates the no-upload requirement.

## Decision
Option 2. Each engine is a separate, lazily loaded WASM module running in its own Web Worker.

## Consequences
- CI needs Rust, `wasm-bindgen-cli` and `wasm-opt`.
- Domain logic is testable natively with `cargo test`.
- WASM size must be watched: budgets in CI.
