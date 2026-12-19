import { useSyncExternalStore } from 'react';
import { parseHash } from '@/app/routes';

const subscribe = (onChange: () => void) => {
  window.addEventListener('hashchange', onChange);
  return () => window.removeEventListener('hashchange', onChange);
};
const read = () => parseHash(window.location.hash);

/** Current route: "" for home, otherwise a tool id. */
export function useRoute(): string {
  return useSyncExternalStore(subscribe, read, () => '');
}
