# Contributing

## Setup

- Rust via rustup. The toolchain is pinned in `engine/rust-toolchain.toml`.
- Node 22.
- `cargo install wasm-bindgen-cli --version 0.2.130 --locked`
- `qpdf`, used by the engine tests to validate output.

```bash
cd web && npm ci && cd ..
./scripts/build-engine.sh          # engine/wasm/* → web/src/engines/*/pkg
cd web && npm run dev
```

The e2e tests for Chinese, Japanese and Korean stamps need the CJK font slices: `scripts/cut-cjk.py /usr/share/fonts/opentype/noto` (Ubuntu or Debian `fonts-noto-cjk`, fontTools from `scripts/requirements-fonts.txt`).

## Checks

CI runs all of these. Run them before pushing:

```bash
cd engine && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd web && npm run check && npm run build && npm run size && npm run e2e
```

## Conventions

**Layers.** See `docs/ARCHITECTURE.md`.
- A tool lives in `web/src/features/<id>/` and must not import other features.
- `components/`, `hooks/` and `platform/` stay generic.
- Rust domain crates have no WebAssembly dependencies.
- Biome enforces the web side.

**One tool, one folder.** Adding or removing a tool shouldn't touch shared code, apart from an engine export when it needs new engine work.

**Engine errors.** Errors carry a stable `code` and a message that makes sense to the person using the app. The Rust engine never panics: `unwrap`, `expect` and unchecked indexing are denied by Clippy outside tests.

**Output validity.** Every code path that writes a PDF is covered by a test that runs `qpdf --check` on the output.

**Main thread.** No file parsing or encoding happens on the main thread. Buffers move to workers by transfer, not copy.

**Commits.** [Conventional Commits](https://www.conventionalcommits.org): `type(scope): summary`, imperative, lower case, no trailing period, at most 72 characters. Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`. Scopes: `engine`, `web`, or a tool id such as `merge-pdf`. The body explains why.

**Pull requests.** `main` only changes through pull requests. One branch per change, named `<type>/<topic>` (e.g. `feat/split-pdf`). Before merging:

- CI is green.
- The change is reviewed: a correctness review of the diff, plus a spec review when it reads or writes PDF or OOXML structure, an architecture review when it adds or restructures features, engines or shared modules, and a performance review when it affects bundle size, workers or hot paths.
- Every finding is fixed by a follow-up commit on the same branch, or answered on the PR. A new PR is only for problems found after merge.

Merge by squash, with the PR title as a Conventional Commit subject.

**Size budgets.** `web/size-budget.json` is enforced in CI, with one wasm budget per engine. If a change raises a budget, the commit message says why.

**Dependencies.** Prefer platform APIs and small in-house code. Any new dependency needs:
- a comparison against at least two alternatives;
- a measured shipped size (for runtime dependencies);
- a permissive license;
- an exact version pin, with default features off;
- an entry in `docs/DEPENDENCIES.md`.

**Architectural decisions.** Record them in `docs/adr/`, starting from `0000-template.md`.
