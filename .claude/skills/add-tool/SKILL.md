---
name: add-tool
description: Add a new tool (e.g. split-pdf, pdf-to-image) end-to-end — feature folder, optional engine operation, tests. Use whenever a new user-facing tool is created or an existing one is removed.
---

# Add (or remove) a tool

A tool is self-contained. Follow the steps in order and verify each one.

## 1. Decide what's needed
- Which engine does the work? Existing (`pdf`, `render`) or new? A new engine follows "Add an engine" in `docs/ARCHITECTURE.md`, starting with an ADR.
- Does the engine already expose the operation? Check `engine/wasm/<engine>/src/lib.rs`.
- Any new dependency? Then stop and run the `add-dependency` skill first.

## 2. Engine operation (only if new engine work)
1. `engine/crates/<domain>/src/<operation>.rs`: a pure function `pub fn <op>(inputs…, opts) -> Result<Vec<u8>, Error>`. No wasm types, no I/O, no panics (`unwrap`/`expect` are forbidden outside tests).
2. Export it in `engine/crates/<domain>/src/lib.rs` (one `pub mod` + `pub use`).
3. Tests in the same file (`#[cfg(test)]`) using `tests/fixtures/`. Assert structure (page count, rotation, …); for operations that write a PDF, also run `qpdf --check` via the shared test helper.
4. One binding function in `engine/wasm/<engine>/src/lib.rs`: convert args, call the domain function, map the error. No logic.
5. Add the method to `web/src/engines/<engine>/worker.ts` and the typed `client.ts`.
→ verify: `cd engine && cargo test && cargo clippy --all-targets -- -D warnings`

## 3. Feature folder
Create `web/src/features/<tool-id>/`:
- `manifest.ts`: `export const manifest: ToolManifest = { id, title, summary, category, icon, accepts, load: () => import('./Tool') }`. `icon` names one of `components/Icon`'s paths; a new one is a path there and a member of `ToolIcon` in `features/types.ts`. `id` is kebab-case and becomes the URL `#/<id>`. `accepts` (`kind`, `multiple`, optional `locked`) decides which picked files the home page offers the tool for.
- `Tool.tsx`: default export. Compose from `@/components/*` and call `@/engines/<engine>/client`. Use `useJob` from `@/hooks/useJob` for running, progress and error state. Take files handed over from the home page: `useSingleFile` does it already; a multi-file tool calls `useHandoff(add)` and `useWindowDrop(add)` with its add handler. Lay the page out with `ToolLayout` (pass `steps`, worded for the tool: what to give, then what to choose if there is anything, e.g. `['Choose a PDF', 'Pick the pages']`; and `dropping`) and end the panel with `ActionBar`: statuses, then the `ResultCard` when done, otherwise the primary `Button`. If the engine works item by item, pass `useJob`'s progress callback to the client and `state.progress` to `Status`.
- Optional `lib/` for pure TS logic (validation, ordering), with tests next to it; `components/` and `hooks/` for the tool's own pieces.
- Never import from another feature or from `@/app`. If two tools need the same thing, move it to `components/` or `hooks/` (UI) or `platform/` (browser helpers), or into the engine.
→ verify: `cd web && npm run check`

## 4. End-to-end test
Add `web/e2e/<tool-id>.spec.ts`: open `#/<tool-id>` and wait for it with `opened(page, title)` (route changes are view transitions), upload fixtures, run, assert the download.
→ verify: `npm run e2e`

## 5. Budgets and docs
- `npm run build && npm run size`. The tool chunk must fit the per-tool budget.
- Update the tool list in `docs/ROADMAP.md` if the scope changed.

## Removing a tool
Delete `web/src/features/<id>/` and `web/e2e/<id>.spec.ts`. If no other tool uses its engine operation, delete the operation module, its `pub mod` line, the binding function and the client method. Run `verify`.
