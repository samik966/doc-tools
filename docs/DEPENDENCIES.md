# Dependency ledger

Every dependency, runtime or dev, is listed here with the alternatives that were checked and why it won. **No entry here, no dependency.**

## Policy

1. **Native first.** If the browser, Rust `std` or Node already does it, use that.
2. **Compare at least two alternatives** (including "write it ourselves") on:
   - shipped size (measured, gzip),
   - maintenance (recent releases, open issues, bus factor),
   - license (MIT / Apache-2.0 / BSD / Zlib only, no copyleft in shipped code),
   - API fit and transitive dependency count,
   - security record.
3. **Measure, don't guess.** Runtime deps need a size number from a real build.
4. **Pin exact versions** (`=x.y.z` in Cargo, exact in `package.json`) and commit lock files.
5. **Disable default features** and enable only what's used.
6. **Record it here** in the same commit that adds it.

## Runtime (shipped to users)

| Dependency | Version | Used for | Shipped cost | Alternatives checked | Why this one |
|---|---|---|---|---|---|
| `react`, `react-dom` | 19.3.1 | UI | ~60 KB gz (shared, cached) | Preact 11 (~5 KB), Solid, vanilla | Chosen by the project owner. Preact via `preact/compat` is the escape hatch if the home budget becomes a problem. |
| `hayro-syntax` | 0.10.0, `default-features=false, features=["std"]` | Read PDFs: xref (tables/streams), object streams, broken-file repair, **decryption** (RC4/AES-128/AES-256) | Together with `pdf-writer`: **106 KB gz** wasm (spike, below) | `lopdf` 0.48 (**330 KB gz**, pulls `getrandom`+JS glue, parser and writer coupled), `pdf` 0.10 (low activity: 87k recent downloads), own parser (months of work to reach the same repair and crypto coverage) | 3× smaller than lopdf, built-in repair and decryption, `no_std`-capable, actively maintained (Typst ecosystem), MIT/Apache-2.0. |
| `pdf-writer` | 0.16.0 | Write PDFs (objects, xref, streams) | included above | `lopdf` writer, hand-written writer | Used by Typst in production; zero-alloc streaming writer; tiny. |
| `miniz_oxide` | 0.8.9, `default-features=false, features=["with-alloc"]` | Inflate inside WASM: hayro-syntax decodes with it, and lossless compression inflates Flate streams strictly, with a size limit | Same version hayro-syntax already links; the direct use adds under 2 KB gz | hayro-syntax's decoder (lenient: returns partial data for damaged streams, no output limit), native `DecompressionStream` (async, JS-side only) | No new crate in the tree. Deflate is done by the browser's `CompressionStream('deflate')` in the worker (images → PDF, lossless compression), so the engine needs no deflate of its own: see ADR 0004. |
| `hayro` | 0.10.0, `default-features=false, features=["embed-fonts"]` | Render pages to pixels (render engine only), with its interpreter, vello_cpu rasteriser, font and image decoders (JPEG, JPEG 2000, JBIG2, CCITT) | **1.31 MB gz**, a separate wasm loaded only by tools that render | pdf.js 6.5 (514 KB gz, decoders on demand, but slower and paints on the main thread), PDFium compiled to wasm (larger, C++ toolchain), own renderer | Same parser as the PDF engine, 2–5× faster than pdf.js per page with equal accuracy, everything stays in the worker: see ADR 0005. All crates MIT/Apache-2.0 (some also Zlib or Unicode-3.0); the embedded Foxit fonts are BSD-3-Clause, credited in `web/public/third-party-notices.txt`. |
| `aes`, `cbc`, `sha2` | 0.9.4, 0.2.1 (`alloc`, `block-padding`), 0.11.3; `default-features=false` | Write AES-256 encryption (revision 6): AES-256-CBC for strings and streams, the algorithm 2.B password hash, key wrapping | **+11.8 KB gz** on the PDF engine, including the handler (compact software backends) | WebCrypto (async only, so a two-phase engine protocol that rewrites every object; no unpadded CBC or ECB), own AES and SHA-2 (smaller, but new constant-time crypto to maintain) | Synchronous inside the importer, constant-time on wasm, widely used. MIT OR Apache-2.0, transitive crates from the same project: see ADR 0007. |
| Atkinson Hyperlegible Next (font files, not a package) | 5.3.1 build from Fontsource, variable `wght` 200–800, latin and latin-ext woff2 | Interface typeface | **34.0 KB** latin on first visit; latin-ext 19.1 KB only when needed | System font stack (0 KB, metrics vary by platform), Public Sans (26.8 KB), Hanken Grotesk (34.7 KB), Schibsted Grotesk (46.8 KB) | Distinct `Il1` and `0O` for file names and page ranges, one variable file for all weights, metric-matched fallback so nothing shifts. SIL OFL 1.1: see ADR 0008. |
| `wasm-bindgen` | 0.2.130 | Rust ↔ JS glue | ~2–5 KB JS glue (measured: whole worker chunk 1.7 KB gz) | raw `extern "C"` ABI with a hand-written loader (smaller but untyped, error-prone for strings/errors) | Standard toolchain, typed TS bindings, used across the ecosystem. |

### Measured in the real build (M0)

| File | gzip |
|---|---:|
| `pdf` engine wasm (merge, incl. reader with decryption + writer) | 124 KB |
| PDF worker JS (glue + RPC) | 1.7 KB |
| Home page JS (React + shell) | 70 KB |
| Merge tool chunk | 1.2 KB |

### Spike: PDF crate sizes (2026-12-19)

Built as `cdylib` for `wasm32-unknown-unknown` with `opt-level="z"`, LTO, `codegen-units=1`, `panic="abort"`, stripped. Each variant parses a PDF and writes one (no `wasm-opt` yet).

| Variant | raw | gzip -9 |
|---|---:|---:|
| empty baseline | 13 KB | 6 KB |
| `miniz_oxide` inflate + deflate | 54 KB | 23 KB |
| `lopdf` load + merge + compress + save | 766 KB | 330 KB |
| `hayro-syntax` + `pdf-writer` | 241 KB | 106 KB |

## Build and dev only (never shipped)

| Dependency | Version | Used for | Alternatives checked | Why this one |
|---|---|---|---|---|
| `vite` | 8.4.4 | Dev server, bundling, code splitting, CSS Modules, `import.meta.glob` | webpack, Parcel, esbuild alone | Requested; fastest DX; native ESM; Rolldown bundler. |
| `@vitejs/plugin-react` | 6.3.1 | React fast refresh + JSX | `@vitejs/plugin-react-swc` | Official; v6 uses Oxc (no Babel). |
| `typescript` | 7.1.2 | Type checking (`tsc --noEmit`) | — | Native (Go) compiler, ~10× faster checks. |
| `@biomejs/biome` | 2.6.11 | Lint + format + import-boundary rules | ESLint 10 + typescript-eslint + react-hooks plugin + Prettier (4+ packages; typescript-eslint doesn't support TS 7 yet), oxlint (no formatter) | One fast binary does lint, format and the layer rules (`noRestrictedImports` per folder, verified in a spike). |
| `vitest` | 5.1.2 | Web unit tests | `node:test` (would need a separate TS/Vite transform) | Shares Vite's config and transforms. |
| `@playwright/test` | 1.66.1 | End-to-end tests in a real browser | Cypress, WebdriverIO | Fast, headless Chromium, already the standard in CI. |
| `wasm-bindgen-cli` | 0.2.130 | Generate JS bindings from the wasm | `wasm-pack` (wraps the same CLI, plus extra steps we don't need) | Fewer moving parts; version pinned to the crate. |
| `binaryen` (npm, provides `wasm-opt`) | 132.0.0 | Shrink wasm (`-Oz`, strip) | GitHub release binary (needs a download step per OS), `wasm-opt` crate (compiles C++ from source, minutes) | Pinned through `package.json`, same binary locally and in CI, no extra install step. |
| `@types/node` | 22.20.8 | Types for Node-side files only (`e2e/`, configs) via `tsconfig.node.json` | none | Keeps browser code from seeing Node APIs while still type-checking tooling code. |
| GitHub Actions: `actions/checkout@v7`, `actions/setup-node@v7`, `actions/cache@v6`, `actions/upload-pages-artifact@v5`, `actions/deploy-pages@v5`, `Swatinem/rust-cache@v2` | — | CI and Pages deploy | `dtolnay/rust-toolchain` (not needed: `engine/rust-toolchain.toml` makes the preinstalled rustup fetch the pinned toolchain) | Official actions plus the de-facto standard Rust cache; one third-party action in total. |
| `qpdf` (CI only, apt) | system | Validate every PDF we write (`qpdf --check`) | — | Reference PDF validator. |
