import { flushSync } from 'react-dom';

/** `route` crossfades the page; `reorder` moves only the named elements. */
type Kind = 'route' | 'reorder';

/**
 * Apply a React state update inside a view transition, so the browser animates
 * between the two layouts. `moving` elements are named for this transition
 * only, so a long list doesn't pay for capturing every item. Without support,
 * or with reduced motion, the update just happens.
 */
export function withViewTransition(kind: Kind, update: () => void, moving: Element[] = []): void {
  if (
    typeof document.startViewTransition !== 'function' ||
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  ) {
    update();
    return;
  }
  const named = moving.filter((el): el is HTMLElement => el instanceof HTMLElement);
  named.forEach((el, i) => {
    el.style.viewTransitionName = `moving-${i}`;
  });
  const run = () => flushSync(update);
  const transition =
    'types' in ViewTransition.prototype
      ? document.startViewTransition({ update: run, types: [kind] })
      : document.startViewTransition(run);
  void transition.finished.finally(() => {
    for (const el of named) el.style.viewTransitionName = '';
  });
}
