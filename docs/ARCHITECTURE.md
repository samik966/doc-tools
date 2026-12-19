# Architecture

Everything runs in the browser. Files never leave the device.

```
┌──────────── web/ (React + TypeScript, main thread) ────────────┐
│  app/  shell, router, home         ui/  generic components     │
│  features/<tool>/  one folder per tool, discovered automatically│
│        │ calls                                                  │
│  engines/<engine>/  typed client → Web Worker (→ WASM module)   │
│  platform/  browser adapters and format helpers (RPC, zip, …)   │
└────────────────────────────────┬───────────────────────────────┘
                                 │ loads lazily (per engine)
┌──────────── engine/ (Rust → WebAssembly) ──────────────────────┐
│  wasm/<engine>/   thin wasm-bindgen surface, no logic           │
│  crates/<domain>/ pure Rust domain logic, no wasm, no I/O       │
└────────────────────────────────────────────────────────────────┘
```

## Folder map

```
doc-tools/
├─ CONTRIBUTING.md           setup, checks, conventions
├─ CLAUDE.md, .claude/       AI-assistant config: skills, review agents, format hook
├─ docs/
│  ├─ ARCHITECTURE.md        this file
│  ├─ DEPENDENCIES.md        ledger: every dependency, alternatives, measured cost
│  ├─ ROADMAP.md             milestones and targets
│  └─ adr/NNNN-*.md          architecture decision records
├─ engine/                   Rust cargo workspace
│  ├─ crates/<domain>/       pdf-ops: merge.rs, split.rs, … (one module per operation);
│  │                         pdf-render: page rendering
│  └─ wasm/<engine>/         pdf, render: one wasm module each, built separately
├─ web/                      Vite + React app
│  └─ src/
│     ├─ app/                shell: App, router, Home, ToolPage, global styles
│     ├─ features/<tool-id>/ manifest.ts · Tool.tsx · (optional) run.ts, *.test.ts
│     ├─ engines/<engine>/   client.ts (public API) · worker.ts · pkg/ (WASM engines; generated, git-ignored)
│     ├─ platform/           worker RPC, files, errors; small format helpers used by
│     │                      several tools or engines (page ranges, ZIP)
│     └─ ui/                 ToolLayout, FilePicker, FileList, Thumbnail, Choice, Field, ResultCard, useJob, …
├─ tests/fixtures/           sample files shared by Rust and web tests
├─ scripts/                  build-engine.sh, check-size.mjs
└─ .github/workflows/        ci.yml (checks, then Pages deploy on main)
```

## Dependency direction (enforced)

```
app ──► features ──► engines ──► platform
  │         │                       ▲
  └────────►└──► ui ────────────────┘   (ui may use platform helpers only)
```

| Layer | May import | Must not import |
|---|---|---|
| `app/` | `features/registry`, `ui`, `platform` | a specific feature's internals |
| `features/<x>/` | `ui`, `engines/*/client`, `platform`, its own files | other features, `app` |
| `engines/<x>/` | `platform`, its own files | `features`, `ui`, `app`, other engines |
| `ui/` | `platform`, other `ui` | `features`, `engines`, `app` |
| `platform/` | nothing in `src` | everything else |

Biome's `noRestrictedImports` enforces this per folder (`web/biome.json`). Imports across layers use the `@/` alias. A relative `../` import out of a feature folder is an error.

On the Rust side the same rule holds: `crates/*` never depend on `wasm/*` or on `wasm-bindgen`. A `wasm/*` crate holds no logic, only argument conversion.

## How a feature plugs in

A feature is a folder. The registry finds it with `import.meta.glob('./*/manifest.ts')`. There's no central list to edit.

```ts
// web/src/features/merge-pdf/manifest.ts
export const manifest: ToolManifest = {
  id: 'merge-pdf',                 // URL: #/merge-pdf
  title: 'Merge PDF',
  summary: 'Combine several PDFs into one, in the order you choose.',
  category: 'organize',
  from: 'PDF', to: 'PDF',
  load: () => import('./Tool'),    // own chunk, loaded on demand
};
```

- **Add a tool:** create `features/<id>/` with a manifest and a component. If it needs new engine work, add a module in `engine/crates/<domain>/` and one export in `engine/wasm/<engine>/`.
- **Remove a tool:** delete its feature folder, plus its engine module and export if nothing else uses them. Nothing else changes.
- **Add an engine** (as `render` in M2, `docx` in M4):
  1. An ADR for the choice and its cost.
  2. A crate in `engine/crates/`, a binding crate in `engine/wasm/<name>/` and `web/src/engines/<name>/` (worker, client).
  3. A `wasm.<name>` budget in `web/size-budget.json`. `build-engine.sh` builds each engine in its own cargo invocation, with extra rustc flags from `wasm/<name>/rustflags` if present, and names its module `pkg/<name>.js`.
  4. CI's clippy and test steps for the new crates, also one engine at a time.
  5. Notices for bundled third-party data in `web/public/third-party-notices.txt`.

  An engine built only on browser APIs (`image`, ADR 0006) is just a worker and a client: no crate, no WASM budget.

  Engines never import each other or share state.

## Engine call path

1. Feature calls `pdf.merge(files)` from `@/engines/pdf/client`.
2. The client lazily starts a dedicated Worker (first call only) and sends the bytes as **transferable** buffers (zero-copy).
3. The worker lazily instantiates the WASM module (`instantiateStreaming`) and calls the Rust export.
4. Rust works entirely in WASM memory and returns one `Vec<u8>`; the worker transfers it back. An engine that serves several queries on one file (render) exposes a wasm class instead: its constructor opens the file, its methods answer queries, and the worker frees it in `finally`.
5. The main thread never parses or encodes files, so the UI never blocks.

Errors cross the boundary as `{ code, message }`. Rust returns `Result<_, JsError>`; the client turns it into a typed `EngineError`.

## Performance rules

- Every tool is its own chunk; every engine is its own WASM file. The home page loads neither.
- Size budgets are checked in CI (`scripts/check-size.mjs`). The numbers live in `web/size-budget.json`.
- No copies of file data on the main thread: pass `Uint8Array`s through, transfer buffers.
- Rust release profile: `opt-level="z"`, LTO, one codegen unit, `panic="abort"`, stripped, then `wasm-opt -Oz`.
- Prefer streaming and lazy parsing over loading everything up front.

## Styling

Plain CSS with design tokens as custom properties (`app/tokens.css`), plus CSS Modules per component (built into Vite, no library). Light and dark themes come from `prefers-color-scheme`.
