/**
 * The service worker from the page's side (ADR 0011): registration, and the
 * signal that a new release is installed and waiting.
 *
 * A waiting release takes over only when `applyUpdate` asks it to; the page
 * then reloads once the new worker controls it. Until then the open page
 * keeps running on the release it loaded with.
 */

let waiting: ServiceWorker | undefined;
const listeners = new Set<() => void>();
const CHECK_EVERY_MS = 30 * 60_000;

/** Register the service worker. Production only: the dev server serves modules, not a release. */
export function registerOffline(): void {
  if (!import.meta.env.PROD || !('serviceWorker' in navigator)) return;
  const start = () => void register().catch(() => undefined);
  // After the page's own requests: install fetches the whole shell.
  if (document.readyState === 'complete') start();
  else addEventListener('load', start, { once: true });
}

async function register(): Promise<void> {
  const base = import.meta.env.BASE_URL;
  const sw = navigator.serviceWorker;
  const registration = await sw.register(`${base}sw.js`, { scope: base });
  if (!sw.controller) {
    // First install: what the page loaded before the worker took it, such as
    // the home picture or a tool opened at once, is stored too.
    sw.addEventListener(
      'controllerchange',
      () => {
        const loaded = performance.getEntriesByType('resource').map((entry) => entry.name);
        sw.controller?.postMessage({ loaded });
      },
      { once: true },
    );
  }
  const offer = (worker: ServiceWorker | null) => {
    // With no controller this is the first install, not an update.
    if (!worker || !sw.controller) return;
    waiting = worker;
    for (const listener of listeners) listener();
  };
  const watch = (worker: ServiceWorker | null) =>
    worker?.addEventListener('statechange', () => {
      if (worker.state === 'installed') offer(worker);
    });
  offer(registration.waiting);
  // The browser's own update check at navigation may be installing one already.
  watch(registration.installing);
  registration.addEventListener('updatefound', () => watch(registration.installing));
  // An open tab, or an installed app, may stay up for days: look for a release on return.
  let checked = Date.now();
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState !== 'visible' || Date.now() - checked < CHECK_EVERY_MS) return;
    checked = Date.now();
    registration.update().catch(() => undefined);
  });
}

/** Whether a service worker controls the page, storing what it fetches for offline use. */
export const storesOffline = () => navigator.serviceWorker?.controller != null;

/** Whether a new release is waiting. For `useSyncExternalStore`. */
export const updateReady = () => waiting !== undefined;

export function onUpdateReady(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Switch to the waiting release and reload. With several tabs open, another
 * may have switched already: then the release is active and this tab only
 * reloads.
 */
export function applyUpdate(): void {
  if (!waiting) return;
  if (waiting.state === 'activating' || waiting.state === 'activated') {
    location.reload();
    return;
  }
  navigator.serviceWorker.addEventListener('controllerchange', () => location.reload(), {
    once: true,
  });
  waiting.postMessage('skip-waiting');
}
