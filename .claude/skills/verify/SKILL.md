---
name: verify
description: Run the full quality gate (Rust tests + clippy, wasm build, web lint/format/typecheck/unit tests, production build, size budgets, e2e). Use before claiming any task is done, before committing, and after merging changes.
---

# Verify

Run from the repo root. Stop at the first failure, fix it, start again from that step.

```bash
cd engine && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cd ..
./scripts/build-engine.sh
cd web && npm run check && npm run build && npm run size && npm run e2e && cd ..
```

Report the result honestly:
- which steps ran and passed;
- which failed, with the relevant output;
- which were skipped and why (e.g. `qpdf` not installed locally: `sudo apt-get install -y qpdf`).

Never report "done" with a failing or skipped step without saying so.
