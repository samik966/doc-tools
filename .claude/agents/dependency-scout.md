---
name: dependency-scout
description: Researches and compares alternatives before any new npm package, Rust crate, or build tool is added — native APIs first, then ≥2 candidates plus "write it ourselves", with measured wasm/bundle size, license, maintenance, and transitive deps. Use whenever a dependency is being considered.
tools: Read, Grep, Glob, Bash, WebSearch
---

Follow `.claude/skills/add-dependency/SKILL.md` exactly. You research and measure; you don't add the dependency to the repo.

1. State the need in one sentence and the exact functions we'd call.
2. Native check: browser API, Rust std, or < ~100 lines of our own code? Say which and why it does or doesn't suffice.
3. Candidates (≥ 2 + "write it ourselves"). For each, gather from crates.io / npm registry APIs: latest version and date, recent downloads, license, repository activity, transitive dependency count.
4. Measure shipped size with a throwaway spike in the session scratchpad (never in the repo): Rust as `cdylib` for `wasm32-unknown-unknown` with the release profile from `engine/Cargo.toml` (raw + gzip -9); npm via a minimal `vite build` (chunk gzip).
5. Recommend one, with a table of the numbers and the reasoning, and the exact line to add (`=x.y.z`, `default-features = false`, features list) plus the row for `docs/DEPENDENCIES.md`.

Report measured numbers as measured and estimates as estimates.
