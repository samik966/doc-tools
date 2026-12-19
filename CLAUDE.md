# CLAUDE.md

Configuration for AI-assisted development with Claude Code. Project rules live in
[`CONTRIBUTING.md`](CONTRIBUTING.md) and [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md);
this file only adds how the assistant should work within them.

## Working principles

1. **Think before coding.** State assumptions. When a request has several readings, list them instead of picking one silently. Push back when a simpler approach exists.
2. **Simplicity first.** Write the minimum code that solves the problem. No speculative features, no single-use abstractions, no unrequested configuration.
3. **Surgical changes.** Touch only what the task needs and match the surrounding style. Remove orphans your own change creates; report other dead code rather than deleting it.
4. **Verifiable goals.** Turn each task into a check (a failing test, a size budget, `qpdf --check`) and loop until it passes. For multi-step work, state the plan as `step → verify`.

## Workflow

- Read `docs/ARCHITECTURE.md` before changing structure. Read `docs/DEPENDENCIES.md` before adding a dependency.
- Use the project skills:
  - `add-tool`: a new tool, end to end.
  - `add-dependency`: the evaluation procedure for any new package, crate or build tool.
  - `rust-engine`: engine code standards.
  - `react-feature`: web code standards.
  - `verify`: the full quality gate.
- Use the project agents for focused review:
  - `architect-reviewer`: layering and coupling.
  - `spec-reviewer`: PDF and OOXML correctness.
  - `perf-auditor`: size and main-thread work.
  - `dependency-scout`: comparing alternatives.
  - `test-writer`: coverage.
- Run `verify` before reporting work as done. Report skipped or failing steps explicitly.

## Pull requests

Follow the pull request rules in `CONTRIBUTING.md`; never push to `main`. For each PR:

1. Run `verify`, push the branch, open the PR.
2. Run `/code-review` on the diff, plus the agents that apply: `spec-reviewer` for PDF or OOXML structure, `architect-reviewer` for new or restructured modules, `perf-auditor` for size, workers or hot paths.
3. Post findings on the PR. Fix them with follow-up commits on the same branch, or reply with the reason a finding doesn't apply.
4. Squash-merge once CI is green and every finding is resolved.

## Commits and docs

- Follow the commit convention in `CONTRIBUTING.md`, e.g. `feat(engine): add split by page ranges`.
- No AI attribution trailers in commits or PRs.
- Docs describe the system for its developers: concise and factual. Decisions go into ADRs, not into chat-style notes.

## Commands

```bash
cd engine && cargo test && cargo clippy --all-targets -- -D warnings
./scripts/build-engine.sh
cd web && npm run check && npm run build && npm run size && npm run e2e
```
