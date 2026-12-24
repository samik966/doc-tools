import { useSyncExternalStore } from 'react';
import { parseHash } from '@/platform/routes';
import { withViewTransition } from '@/platform/view-transition';

const subscribe = (onChange: () => void) => {
  // Crossfade between pages where the browser supports view transitions.
  const changed = () => withViewTransition('route', onChange);
  window.addEventListener('hashchange', changed);
  return () => window.removeEventListener('hashchange', changed);
};
const read = () => parseHash(window.location.hash);

/** Current route: "" for home, otherwise a tool id. */
export function useRoute(): string {
  return useSyncExternalStore(subscribe, read, () => '');
}
