---
name: rust-engine
description: Coding standards for the Rust engine (engine/crates, engine/wasm) — errors, no panics, memory, performance, size, testing. Use whenever writing or reviewing Rust in this repo.
---

# Rust engine standards

## Structure
- `engine/crates/<domain>/`: pure logic. No `wasm-bindgen`, no `web-sys`, no I/O, no global state.
- One module per operation (`merge.rs`, `split.rs`…). Shared primitives (object copier, page tree helpers) live in their own module and know nothing about specific operations.
- `engine/wasm/<engine>/`: one `#[wasm_bindgen]` function per operation, only converting arguments and errors. When several queries share one parsed file (rendering pages), expose a `#[wasm_bindgen] struct` instead: the constructor opens the file, one method per query, and the JS caller frees it.

## Errors
- Domain functions return `Result<T, Error>`. `Error` is an enum with a stable `code()` (`"encrypted"`, `"invalid_pdf"`, `"empty_input"`…) and a plain-language `Display` message a user can act on.
- `unwrap`, `expect`, `panic!`, indexing that can go out of bounds: forbidden outside tests. Use `?`, `get()`, `checked_*`. A panic in WASM aborts the whole worker.

## Performance and memory
- Borrow input (`&[u8]`), or take ownership (`Vec<u8>` into an `Arc`); don't clone file buffers. Return one `Vec<u8>`.
- Pre-size vectors when the size is known (`Vec::with_capacity`).
- No `HashMap` with default SipHash in hot paths if a `Vec` indexed by object number works.
- Avoid `format!` in hot loops; write directly into the output buffer.

## Size
- Release profile is size-tuned (`opt-level="z"`, LTO, `codegen-units=1`, `panic="abort"`, strip). Don't change it without measuring.
- No `serde`/`serde_json` across the boundary unless measured and justified: pass primitives, slices and small structs.
- Every new crate goes through the `add-dependency` skill.

## Testing
- Unit tests next to the code; fixtures from `tests/fixtures/`.
- Every function that writes a PDF has a test that runs `qpdf --check` on the output (helper in the crate's `test_util`). The helper skips with a clear message if qpdf is missing locally, but CI always has it.
- Test the unhappy paths: encrypted input, broken xref, empty input, zero pages.

## Style
- `cargo fmt`, `cargo clippy -- -D warnings` clean.
- Doc comment on every public item: what it does, what it returns on error.
