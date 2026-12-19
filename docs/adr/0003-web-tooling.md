# 0003. Web tooling: Vite 8, TypeScript 7, Biome, Vitest, Playwright

- Status: accepted
- Date: 2026-12-19

## Context
We want few dev dependencies, fast feedback, and enforced layer boundaries.

## Options
- Lint/format: ESLint 10 + typescript-eslint + react-hooks plugin + Prettier (typescript-eslint supports TS < 6.1 only) **vs** Biome 2.6 (single binary, lint + format + `noRestrictedImports` per folder) **vs** oxlint (no formatter).
- Tests: Vitest (reuses Vite config) vs `node:test` (needs its own TS transform).

## Decision
Vite 8 + @vitejs/plugin-react 6, TypeScript 7 (`tsc --noEmit` only), Biome 2.6, Vitest 5, Playwright 1.66.

## Consequences
One lint/format tool, with layer rules checked on every run. See DEPENDENCIES.md for versions.
