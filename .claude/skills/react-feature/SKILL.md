---
name: react-feature
description: Coding standards for the React + TypeScript web app (features, ui, engines, platform) — composition, state, accessibility, performance, styling. Use whenever writing or reviewing code in web/.
---

# React + TypeScript standards

## Composition
- Features compose generic pieces from `@/ui`. A component that knows about PDFs belongs in a feature, not in `ui/`.
- Shared state is local to the feature. No global store; no context except the app shell's.
- Props in, events out. No prop drilling more than 2 levels: compose with `children` instead.

## State and effects
- Derive, don't store: compute from props/state during render instead of syncing with `useEffect`.
- Long work goes through `useJob` (status, progress, result, error) and the engine client. Never parse files in a component.
- Object URLs from `URL.createObjectURL` are revoked when the component unmounts or the result changes.

## TypeScript
- `strict` on. No `any`. No non-null `!` assertions on data from files or the engine; check instead.
- Public types for each layer live next to it (`ui/types.ts`, `features/types.ts`).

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
- Design tokens in `app/tokens.css`; components use CSS Modules (`*.module.css`). No inline style objects except for dynamic values.
- Respect `prefers-reduced-motion` and `prefers-color-scheme`.

## Testing
- Pure logic (`run.ts`, `platform/*`) has Vitest unit tests.
- Each tool has one Playwright e2e test of the happy path.
