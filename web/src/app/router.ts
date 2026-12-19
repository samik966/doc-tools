import { useSyncExternalStore } from 'react';

// Hash routing (#/merge-pdf) works on any static host, GitHub Pages included,
// with no server rewrites.
const subscribe = (onChange: () => void) => {
  window.addEventListener('hashchange', onChange);
  return () => window.removeEventListener('hashchange', onChange);
};
const read = () => window.location.hash.replace(/^#\/?/, '');

/** Current route: "" for home, otherwise a tool id. */
export function useRoute(): string {
  return useSyncExternalStore(subscribe, read, () => '');
}

export const toolHref = (id: string) => `#/${id}`;
