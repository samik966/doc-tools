// The one React import in platform/: flushSync, so a state update can run
// inside the browser's view transition callback. Nothing else from React.
import { flushSync } from 'react-dom';

/** `route` crossfades the page; `reorder` moves only the named elements. */
type Kind = 'route' | 'reorder';

/** A transition whose update hasn't run yet: handlers still see the old state. */
let updatePending = false;
let calls = 0;

/**
 * Apply a React state update inside a view transition, so the browser animates
 * between the two layouts. `moving` elements are named for this transition
 * only, so a long list doesn't pay for capturing every item. Without support,
 * or with reduced motion, the update just happens.
 *
 * While an earlier update is still pending, a reorder is ignored (its handler
 * holds state from before that update, so applying it would undo or repeat a
 * move) and a route change is applied directly.
 */
export function withViewTransition(kind: Kind, update: () => void, moving: Element[] = []): void {
  if (updatePending) {
    if (kind === 'route') update();
    return;
  }
  if (
    typeof document.startViewTransition !== 'function' ||
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  ) {
    update();
    return;
  }
  const call = ++calls;
  const named = moving.filter((el): el is HTMLElement => el instanceof HTMLElement);
  const names = named.map((el, i) => {
    const name = `moving-${call}-${i}`;
    el.style.viewTransitionName = name;
    return name;
  });
  updatePending = true;
  const run = () => {
    updatePending = false;
    flushSync(update);
  };
  const transition =
    'types' in ViewTransition.prototype
      ? document.startViewTransition({ update: run, types: [kind] })
      : document.startViewTransition(run);
  // A transition skipped by a newer one rejects these; that is expected.
  const ignore = () => {};
  transition.ready.catch(ignore);
  transition.updateCallbackDone.catch(() => {
    updatePending = false;
  });
  const cleanup = () => {
    named.forEach((el, i) => {
      // A newer transition may have named the same element; leave its name.
      if (el.style.viewTransitionName === names[i]) el.style.viewTransitionName = '';
    });
  };
  transition.finished.then(cleanup, cleanup);
}
