---
name: react-feature
description: Coding standards for the React + TypeScript web app (app, features, components, hooks, engines, platform) — composition, state, accessibility, performance, styling. Use whenever writing or reviewing code in web/.
---

# React + TypeScript standards

## Structure
- Shared presentational components live in `components/<Name>/` (`Name.tsx`, `Name.module.css`, and an `index.ts` that re-exports only that component); shared hooks in `hooks/`. Shared components don't import shared hooks, and hooks never render.
- Inside a feature: `Tool.tsx` at the root, then `components/`, `hooks/` and `lib/` (pure functions) only when needed.
- Import shared code from its module (`@/components/Button`), never through a folder-wide barrel.
- A component that knows about PDFs belongs in a feature, not in `components/`.

## Composition
- Shared state is local to the feature. No global store; no context except the app shell's.
- Props in, events out. No prop drilling more than 2 levels: compose with `children` instead.

## State and effects
- Derive, don't store: compute from props/state during render instead of syncing with `useEffect`.
- Long work goes through `useJob` (status, progress, result, error) and the engine client. Never parse files in a component.
- Object URLs from `URL.createObjectURL` are revoked when the component unmounts or the result changes.

## TypeScript
- `strict` on. No `any`. No non-null `!` assertions on data from files or the engine; check instead.
- Types live next to the code that owns them (`features/types.ts`, a component's props in its file).

## Accessibility
- Every control is a real `<button>`/`<input>`/`<label>`; 44 px minimum touch target; visible focus ring.
- Drop zones are also keyboard-activatable file pickers.
- Progress and results are announced (`aria-live="polite"`).
- Colour contrast ≥ 4.5:1 in both themes.

## Performance
- Tool components are lazy (`manifest.load`). Never import a feature's `Tool` eagerly.
- Prefetch on intent: the home card calls `manifest.load()` on hover/focus.
- Large lists (pages, files) are virtualised or windowed past ~200 items.
- Images and thumbnails use `loading="lazy"` / `IntersectionObserver`.

## Styling
- Design tokens in `app/styles/tokens.css` (see `docs/DESIGN.md`); components use CSS Modules (`*.module.css`). No inline style objects except for dynamic values.
- Respect `prefers-reduced-motion` and `prefers-color-scheme`.

## Testing
- Pure logic (a feature's `lib/`, `platform/*`) has Vitest unit tests.
- Each tool has one Playwright e2e test of the happy path.
