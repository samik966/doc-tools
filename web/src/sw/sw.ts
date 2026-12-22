/// <reference lib="webworker" />
/**
 * Service worker: keeps the app usable offline (ADR 0011).
 *
 * - Install stores the release's shell, copies unchanged files from the
 *   earlier release's cache and fetches new versions of files used before.
 * - Requests for the page and for the release's hashed files are answered
 *   from the cache, falling back to the network; hashed files fetched on
 *   demand (engines, document fonts, pictures) are stored as they arrive.
 * - A new release waits until the page asks it to take over, so a running
 *   job is never cut off; see `platform/offline.ts`.
 *
 * Built as a classic script with no imports at run time: `BUILD` is
 * prepended by `vite/offline.ts`.
 */
import { type Build, plan } from './plan';

declare const self: ServiceWorkerGlobalScope;
declare const BUILD: Build;

const PREFIX = 'doc-tools-';
const CACHE = PREFIX + BUILD.version;
const scope = self.registration.scope;
const assets = new Set(BUILD.assets);

/** A path relative to the scope, or undefined outside it. */
const relative = (url: string) => (url.startsWith(scope) ? url.slice(scope.length) : undefined);
/** Revalidate with the server: the page and manifest keep their names across releases. */
const request = (path: string) => new Request(scope + path, { cache: 'no-cache' });

async function install(): Promise<void> {
  const cache = await caches.open(CACHE);
  const earlier = (await caches.keys()).filter((name) => name.startsWith(PREFIX) && name !== CACHE);
  const found = new Map<string, Response>();
  for (const name of earlier) {
    const old = await caches.open(name);
    for (const req of await old.keys()) {
      const path = relative(req.url);
      const response = path === undefined ? undefined : await old.match(req);
      if (path !== undefined && response) found.set(path, response);
    }
  }
  const { copy, fetch: needed, refresh } = plan(BUILD, found.keys());
  await Promise.all(
    copy.map((path) => {
      const response = found.get(path);
      return response ? cache.put(scope + path, response) : undefined;
    }),
  );
  await cache.addAll(needed.map(request));
  // Best effort: without the network, the file is fetched on its next use.
  await Promise.allSettled(refresh.map((path) => cache.add(request(path))));
}

self.addEventListener('install', (event) => event.waitUntil(install()));

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys())
        if (name.startsWith(PREFIX) && name !== CACHE) await caches.delete(name);
      // The first release takes the open page at once, so what it fetches is stored.
      await self.clients.claim();
    })(),
  );
});

self.addEventListener('message', (event) => {
  if (event.data === 'skip-waiting') void self.skipWaiting();
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const path = relative(req.url.replace(/[?#].*$/, ''));
  if (path === undefined) return;
  // Routes live in the hash, so every page is the one document.
  if (req.mode === 'navigate' && (path === '' || path === 'index.html')) {
    event.respondWith(cached(event, ''));
  } else if (assets.has(path) || BUILD.shell.includes(path)) {
    event.respondWith(cached(event, path));
  }
});

/**
 * The stored copy of `path`, or the network's. A hashed file is stored as it
 * streams to the page, which can start compiling an engine before it is all here.
 */
async function cached(event: FetchEvent, path: string): Promise<Response> {
  const cache = await caches.open(CACHE);
  const hit = await cache.match(scope + path);
  if (hit) return hit;
  const response = await fetch(event.request);
  if (response.ok && assets.has(path)) event.waitUntil(cache.put(scope + path, response.clone()));
  return response;
}
