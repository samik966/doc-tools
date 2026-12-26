# Architecture

Everything runs in the browser. Files never leave the device.

```
┌──────────── web/ (React + TypeScript, main thread) ────────────┐
│  app/  shell, pages                components/, hooks/  shared  │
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
│  ├─ DESIGN.md              interface: tokens, type, layout, motion
│  ├─ ROADMAP.md             milestones and targets
│  └─ adr/NNNN-*.md          architecture decision records
├─ engine/                   Rust cargo workspace
│  ├─ crates/<domain>/       pdf-ops: merge.rs, split.rs, … (one module per operation);
│  │                         pdf-render: page rendering; typeset: fonts, line breaking,
│  │                         pagination, PDF output; docx: reads Word documents into typeset;
│  │                         pdf-image: JPEG and PNG embedding (Images to PDF, Word to PDF);
│  │                         pdf-font: TrueType reading, subsetting and embedding (Word to PDF, text stamps);
│  │                         pdf-docx: reads a PDF's text, lists, tables, pictures and links into a Word document;
│  │                         png-reduce: PNG with a palette of at most 256 colours (Compress Images);
│  │                         text-shape: bidi, font choice and OpenType shaping for text stamps (CJK fonts in slices, ADR 0022)
│  └─ wasm/<engine>/         pdf, render, docx, pdf-docx, image, shape: one wasm module each, built separately
├─ web/                      Vite + React app
│  └─ src/
│     ├─ app/                shell: App, ErrorBoundary, UpdateNotice, BrowserNotice, hooks/ (useRoute),
│     │                      pages/<Page>/ (Home, ToolPage), styles/ (tokens, global)
│     ├─ features/<tool-id>/ manifest.ts, Tool.tsx; when needed Tool.module.css,
│     │                      components/, hooks/ and lib/ (pure logic, with tests)
│     ├─ engines/<engine>/   client.ts (public API) · worker.ts · pkg/ (WASM engines; generated, git-ignored)
│     ├─ platform/           fonts/ embedded in PDFs (cut by scripts/cut-fonts.py) and their loader, worker RPC and pools
│     │                      (with progress), files, errors, input size and pixel limits, image headers, output names, hash
│     │                      routes, the browser feature check, the home-to-tool file
│     │                      handoff, view transitions, service worker registration, engine
│     │                      loading (load-once); small
│     │                      format helpers used by several
│     │                      tools or engines (page ranges, ZIP)
│     ├─ components/<Name>/  shared presentational components: Name.tsx, Name.module.css,
│     │                      index.ts (ActionBar, Button, FileList, Icon, ToolLayout, …)
│     ├─ hooks/              shared hooks: useJob, useSingleFile, useFileChecks, useHandoff, useWindowDrop
│     └─ sw/                 service worker (sw.ts) and its cache rules (plan.ts): offline use
│  ├─ vite/                  build plugins: offline.ts writes sw.js with the release's file list; cjk-fonts.ts bundles the CJK slices
│  └─ public/                manifest.webmanifest, icons/, files served as they are
├─ tests/fixtures/           sample files shared by Rust and web tests
├─ scripts/                  build-engine.sh, check-size.mjs, cut-fonts.py, cut-cjk.py (CJK slices into web/fonts-cjk, not committed)
└─ .github/workflows/        ci.yml (checks, then Pages deploy on main)
```

## Dependency direction (enforced)

```
app ──► features ──► engines ──► platform
 │ │       │           ▲           ▲
 │ └───────┼───────────┘           │   (app: engine clients, loaded on demand)
 └────────►└──► components, hooks ─┘   (shared layers use platform only)
```

| Layer | May import | Must not import |
|---|---|---|
| `app/` | `features/registry`, `components`, `hooks`, `engines/*/client` (dynamic import, to inspect a picked file), `platform` | a specific feature's internals, engine internals |
| `features/<x>/` | `components`, `hooks`, `engines/*/client`, `platform`, its own files | other features, `app` |
| `engines/<x>/` | `platform`, its own files | `features`, `components`, `hooks`, `app`, other engines |
| `components/` | `platform`, other `components` | `hooks`, `features`, `engines`, `app` |
| `hooks/` | `platform`, other `hooks` | `components`, `features`, `engines`, `app` |
| `platform/` | nothing in `src`; from React only `react-dom`'s `flushSync`, for view transitions | everything else |
| `sw/` | its own files | everything else: it runs in the service worker, apart from the app |

Biome's `noRestrictedImports` enforces this per folder (`web/biome.json`), including `features/registry.ts` and `types.ts`, which import no other layer. Imports across layers use the `@/` alias. A relative `../` import out of a feature folder is an error; a feature has at most one level of subfolders.

Folders follow the usual React split: components render, hooks hold state and effects, `lib/` holds pure functions. Shared code is imported from its own module (`@/components/Button`, `@/hooks/useJob`), not through a folder-wide barrel file or a deep path into its folder.

On the Rust side the same rule holds: `crates/*` never depend on `wasm/*` or on `wasm-bindgen`. A `wasm/*` crate holds no logic, only argument conversion.

## How a feature plugs in

A feature is a folder. The registry finds it with `import.meta.glob('./*/manifest.ts')`. There's no central list to edit.

```ts
// web/src/features/merge-pdf/manifest.ts
export const manifest: ToolManifest = {
  id: 'merge-pdf',                 // URL: #/merge-pdf
  title: 'Merge PDF',
  summary: 'Combine several PDFs into one, in the order you choose.',
  category: 'organize',            // its group on the home page, and its colour
  icon: 'merge',                   // its mark: an icon in components/Icon
  accepts: { kind: 'pdf', multiple: true },  // offered on the home page for these files
  load: () => import('./Tool'),    // own chunk, loaded on demand
};
```

The home page takes files first. It offers the tools whose `accepts` matches them; for a single PDF it asks the PDF engine how the file is protected: a password-protected file is offered only the tools with `accepts.locked` (Unlock); one with permission limits lists them first. Choosing a tool parks the files in `platform/handoff.ts`, and the tool takes them on mount through `useHandoff` (built into `useSingleFile`), so it opens with the files loaded.

- **Add a tool:** create `features/<id>/` with a manifest and a component. Its page is a `ToolLayout` with one or two numbered `steps`: what to give, and what to choose, if there is anything (ADR 0016). A new icon is a path in `components/Icon` and a member of `ToolIcon` in `features/types.ts`. If it needs new engine work, add a module in `engine/crates/<domain>/` and one export in `engine/wasm/<engine>/`. Errors are shown with `ErrorNotice`, which offers Try again for failures a second try may fix (`retryable` in `platform/errors.ts`) and, for a password-protected file, a link to the tool whose manifest has `accepts.locked`, which the tool page provides. A tool checks each file as it's picked: a single-file tool through `useSingleFile`'s `inspect`, a multi-file tool through `useFileChecks`, which flags a file's problem on its row in the list (a row names the problem only; Unlock it first is offered by `ErrorNotice` alone). Tools that decode pictures check them with `pictureProblem`. A single-file tool gets the input size check from `useSingleFile`; a multi-file tool checks with `fitting` from `platform/limits.ts`, counting its files together or, with `accepts.oneAtATime` in its manifest, each alone (ADR 0013).
- **Remove a tool:** delete its feature folder, plus its engine module and export, and its icon's path and `ToolIcon` member, if nothing else uses them. Nothing else changes.
- **A new kind of input file** (as `docx` in M4) is shared, not owned by one tool: its `Accepts` kind in `features/types.ts`, its check in `platform/files.ts`, `app/pages/Home/match.ts` and the home picker's `accept`.
- **Add an engine** (as `render` in M2, `docx` in M4):
  1. An ADR for the choice and its cost.
  2. A crate in `engine/crates/`, a binding crate in `engine/wasm/<name>/` and `web/src/engines/<name>/` (worker, client).
  3. A `wasm.<name>` budget in `web/size-budget.json`. `build-engine.sh` builds each engine in its own cargo invocation, with extra rustc flags from `wasm/<name>/rustflags` if present, and names its module `pkg/<name>.js`.
  4. CI's clippy and test steps for the new crates, also one engine at a time.
  5. Notices for bundled third-party data in `web/public/third-party-notices.txt`.

  The `image` engine is built on browser APIs (ADR 0006) and loads its WASM module only for PNG colour reduction (ADR 0018), from inside its worker.

  Engines never import each other or share state. A feature that needs two chains them: Word to PDF passes the docx engine's output through the PDF engine's `compress`.

## Engine call path

1. Feature calls `pdf.merge(files)` from `@/engines/pdf/client`.
2. The client lazily starts a dedicated Worker (first call only) and sends the bytes as **transferable** buffers (zero-copy).
3. The worker lazily instantiates the WASM module (`instantiateStreaming`) and calls the Rust export.
4. Rust works entirely in WASM memory and returns one `Vec<u8>`; the worker transfers it back. An engine that serves several queries on one file (render) exposes a wasm class instead: its constructor opens the file, its methods answer queries, and the worker frees it in `finally`.
5. The main thread never parses or encodes files, so the UI never blocks.
6. A worker whose wasm memory is over 128 MB after a call asks to be ended, since wasm memory never shrinks; the client ends it once no call is pending, and the next call starts a fresh one. The render worker doesn't ask while documents are open for thumbnails.
7. A tool's job runs through `useJob`, which passes the job its progress callback and an `AbortSignal`; the tool forwards both to its engine calls (`call?: CallOptions`). Cancel, a changed file or option, a new run or leaving the tool aborts it: WebAssembly can't be interrupted mid-call, so the client ends the worker. The call rejects with `cancelled`, any other call on that worker with `interrupted` (retryable: thumbnails reopen their document, and a file check caught by it flags nothing), and the next call starts a fresh worker.
8. A batch of independent items (images to convert or compress, pages to render as images) runs over a pool of workers of one engine, one per core less one, at most four (`platform/pool.ts`, ADR 0027). Tools that write one document stay on one worker.
9. Lists of a document's pages (the page organizer, Fill & Sign) render only the pages near view, each placed at its position (`hooks/useNearRows`, ADR 0028), so a document of thousands of pages lays out as a few dozen.

Errors cross the boundary as `{ code, message }`. Rust returns `Result<_, JsError>`; the client turns it into a typed `EngineError`.

## Performance rules

- Every tool is its own chunk; every engine is its own WASM file. The home page loads neither.
- Size budgets are checked in CI (`scripts/check-size.mjs`). The numbers live in `web/size-budget.json`.
- No copies of file data on the main thread: pass `Uint8Array`s through, transfer buffers.
- Rust release profile: `opt-level="z"`, LTO, one codegen unit, `panic="abort"`, stripped, then `wasm-opt -Oz`.
- Prefer streaming and lazy parsing over loading everything up front.
- PDF output that is about the input's size is sized from it (`Output::sized_for`), not grown by doubling.
- Inputs are capped per device class, and each file picker shows the limit (ADR 0013).

## Styling

Plain CSS with design tokens as custom properties (`app/styles/tokens.css`), plus CSS Modules per component (built into Vite, no library). Light and dark themes come from `prefers-color-scheme`.

## Offline

A service worker (`web/src/sw/sw.ts`, ADR 0011) answers the page's requests from its caches: one for hashed files, shared by all releases, and a small one per release for the page, manifest and icons. Install stores the shell: the page, every script and stylesheet, the interface font, the manifest and icons. Engines, document fonts and pictures are stored when first fetched, so each tool works offline once used; engines load through `platform/load-once.ts`, which reports a failed download and retries it. A new release installs in the background and waits; `UpdateNotice` offers to reload into it, and the previous release's files stay until the next update for tabs still running it. The build plugin `web/vite/offline.ts` writes the release's file list and the page's digest into `sw.js`, so any changed file gives a new service worker. The CJK font slices are named by their folder alone (ADR 0022).
