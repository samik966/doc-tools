# Doc Tools

Private PDF, Word and image tools that run **entirely in your browser**. Files are processed on your device by a Rust engine compiled to WebAssembly. Nothing is uploaded. After the first visit the app works offline, and it can be installed from the browser.

**Live:** https://samik966.github.io/doc-tools/

| Tool | Status |
|---|---|
| Merge PDF | ✅ |
| Split PDF | ✅ |
| Rotate PDF | ✅ |
| Extract or delete pages | ✅ |
| Organize pages visually (reorder, turn, remove) | ✅ |
| Images → PDF (JPG, PNG and any format the browser decodes) | ✅ |
| Page numbers | ✅ |
| Watermark | ✅ |
| Fill & Sign (fill in forms, lock the answers; text, dates, ticks and a drawn signature on any page) | ✅ |
| Compress (Light, Recommended or Strong, or a resolution and quality of your own; pictures in black and white or kept exactly on request) | ✅ |
| PDF → images (PNG, JPEG, WebP) | ✅ |
| Image convert (to PNG, JPEG, WebP; metadata removed) | ✅ |
| Compress images (Light, Recommended or Strong, or a quality, size and format of your own; PNG reduced to 256 colours where that doesn't show; a batch as a ZIP; location and camera data removed) | ✅ |
| Unlock (remove a password or permission limits) | ✅ |
| Protect (AES-256 password, permission limits) | ✅ |
| Word → PDF (real text, styles, lists, tables, headers and footers, pictures, footnotes) | ✅ |
| PDF → Word (editable text, lists, tables, pictures, links, headers and footers) | ✅ |

Roadmap: [`docs/ROADMAP.md`](docs/ROADMAP.md) · Structure: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) · Design: [`docs/DESIGN.md`](docs/DESIGN.md) · Dependencies: [`docs/DEPENDENCIES.md`](docs/DEPENDENCIES.md) · Decisions: [`docs/adr/`](docs/adr)

## Develop

Requirements: Rust (rustup; the toolchain is pinned in `engine/rust-toolchain.toml`), Node 22, `cargo install wasm-bindgen-cli --version 0.2.130 --locked`, `qpdf` and `pdftotext` (poppler) for engine tests.

```bash
cd web && npm ci && cd ..
./scripts/build-engine.sh        # Rust → web/src/engines/*/pkg
cd web && npm run dev            # http://localhost:5173/doc-tools/
```

Chinese, Japanese and Korean stamps need the CJK font slices, which aren't committed: install `fonts-noto-cjk` and fontTools, then run `scripts/cut-cjk.py` (ADR 0022). Without them, such text is reported as unsupported.

Checks and conventions: [`CONTRIBUTING.md`](CONTRIBUTING.md).

## How it's organised

- `engine/crates/*`: pure Rust logic, one module per operation.
- `engine/wasm/*`: thin WebAssembly bindings.
- `web/src/features/<tool>/`: one folder per tool, discovered automatically. Delete the folder and the tool is gone.
- `web/src/{ui,platform,engines,app}`: shared layers with enforced import rules.

Every push to `main` runs the tests and deploys to GitHub Pages (`.github/workflows/ci.yml`).
