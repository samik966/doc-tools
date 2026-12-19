---
name: add-dependency
description: Mandatory procedure before adding any npm package, Rust crate, or build tool. Compares alternatives (incl. native APIs and writing it ourselves), measures size, checks license and maintenance, records the decision. Use before any `npm install`, `cargo add`, or new Cargo.toml / package.json entry.
---

# Add a dependency

No dependency enters without these steps. For a deep comparison, delegate steps 1–3 to the `dependency-scout` agent.

1. **Native check.** Can a browser API (CompressionStream, crypto.subtle, createImageBitmap, OffscreenCanvas, Intl.Segmenter, Streams…), Rust `std`, or ~100 lines of our own code do it? If yes, do that and stop.
2. **Candidates.** List ≥ 2 real alternatives, plus "write it ourselves". For each record:
   - latest version and release date, recent downloads, open issues trend, number of maintainers;
   - license (allowed: MIT, Apache-2.0, BSD, Zlib, ISC; no GPL/LGPL/AGPL in shipped code);
   - transitive dependency count (`cargo tree -e normal`, `npm ls --all`);
   - API fit for our use (link the exact functions we'd call).
3. **Measure.** For anything shipped to users, build a throwaway spike in the scratchpad (never in the repo):
   - Rust: `cdylib`, `wasm32-unknown-unknown`, release profile from `engine/Cargo.toml`, report raw + `gzip -9` size.
   - npm: `vite build` of a file importing only what we use, report chunk gzip size.
4. **Decide.** Pick the smallest option that fully covers the need. Ties go to the better-maintained one.
5. **Add it properly.**
   - Cargo: exact version `=x.y.z`, `default-features = false`, explicit `features = [...]`.
   - npm: exact version (no `^`/`~`); `dependencies` only if shipped, otherwise `devDependencies`.
   - Commit the lock file.
6. **Record.** Add a row to `docs/DEPENDENCIES.md` (version, purpose, measured cost, alternatives, why). If it shapes the architecture, add an ADR.
7. **Verify.** Run the `verify` skill; the size budget must still pass.
