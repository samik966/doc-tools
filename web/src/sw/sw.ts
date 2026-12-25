/// <reference lib="webworker" />
/**
 * Service worker: keeps the app usable offline (ADR 0011).
 *
 * - Hashed files (`assets/…`) live in one cache shared by all releases: a
 *   hashed file never changes, so a release adds only what is new. The
 *   page, manifest and icons, whose names stay, live in a cache per release.
 *   The CJK font slices are hashed by their folder (ADR 0022).
 * - Install stores the release's shell and new versions of files used
 *   before (engines, fonts), so tools that worked offline keep working.
 * - Requests for the page and hashed files are answered from the caches,
 *   falling back to the network; hashed files fetched on demand are stored
 *   as they arrive.
 * - A new release waits until a page asks it to take over, so a running job
 *   is never cut off; see `platform/offline.ts`. The files of the release it
 *   replaces stay until the next update, for tabs still running it.
 *
 * Built as a classic script with no imports at run time: `BUILD` is
 * prepended by `vite/offline.ts`.
 */
import { type Build, hashed, plan, type Release, retire } from './plan';

declare const self: ServiceWorkerGlobalScope;
declare const BUILD: Build;

const PREFIX = 'doc-tools-';
/** Hashed files, all releases. */
const SHARED = `${PREFIX}assets`;
/** This release's page, manifest and icons, and its record. */
const PAGE = `${PREFIX}page-${BUILD.version}`;
/** A release's record in its page cache: when it became active, and its hashed files. */
const RECORD = '.release';

const scope = self.registration.scope;
const assets = new Set(BUILD.assets);
const shell = new Set(BUILD.shell);
const shared = caches.open(SHARED);
const pageCache = caches.open(PAGE);

/** A path relative to the scope (the scope itself without its slash too), or undefined outside it. */
function relative(url: string): string | undefined {
  const bare = url.replace(/[?#].*$/, '');
  if (bare === scope.slice(0, -1)) return '';
  return bare.startsWith(scope) ? bare.slice(scope.length) : undefined;
}

/** Listed hashed files, or in the release's CJK font folder. */
const isHashed = (path: string) => hashed(BUILD, path, assets);

/** Hashed files never change: only the page, manifest and icons are revalidated. */
const request = (path: string) =>
  new Request(scope + path, isHashed(path) ? {} : { cache: 'no-cache' });

const cacheFor = (path: string) => (isHashed(path) ? shared : pageCache);

async function install(): Promise<void> {
  try {
    const stored = (await (await shared).keys()).flatMap((req) => relative(req.url) ?? []);
    const { fetch: needed, refresh } = plan(BUILD, stored);
    const [files, named] = [
      needed.filter((p) => assets.has(p)),
      needed.filter((p) => !assets.has(p) && p !== ''),
    ];
    await Promise.all([
      page(),
      (await shared).addAll(files.map(request)),
      (await pageCache).addAll(named.map(request)),
    ]);
    // Best effort, and not on a connection set to save data: without it, the
    // file is fetched on its next use.
    if (!(navigator as { connection?: { saveData?: boolean } }).connection?.saveData)
      await Promise.allSettled(refresh.map(async (p) => (await shared).add(request(p))));
  } catch (error) {
    // No half-stored release: the browser tries the install again later.
    await caches.delete(PAGE);
    throw error;
  }
}

/**
 * Store the page, if it is this release's. Just after a deploy a CDN edge
 * may still serve the earlier page, whose files this release doesn't have.
 */
async function page(): Promise<void> {
  const response = await fetch(request(''));
  const digest = await crypto.subtle.digest('SHA-256', await response.clone().arrayBuffer());
  const hex = [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, '0')).join('');
  if (!response.ok || hex !== BUILD.page) throw new Error('The page is not this release’s yet.');
  await (await pageCache).put(scope, response);
}

self.addEventListener('install', (event) => event.waitUntil(install()));

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const record: Release = { activated: Date.now(), assets: BUILD.assets, cjk: BUILD.cjk };
      await (await pageCache).put(scope + RECORD, Response.json(record));
      // The release active until now stays, for other tabs still running it.
      const names = (await caches.keys()).filter(
        (name) => name.startsWith(`${PREFIX}page-`) && name !== PAGE,
      );
      const earlier = await Promise.all(
        names.map(async (name) => ({
          name,
          release: (await (await caches.match(scope + RECORD, { cacheName: name }))?.json()) as
            | Release
            | undefined,
        })),
      );
      const cache = await shared;
      const stored = new Map<string, Request>();
      for (const req of await cache.keys()) stored.set(relative(req.url) ?? req.url, req);
      const { pages, files } = retire(BUILD, earlier, [...stored.keys()]);
      await Promise.all([
        ...pages.map((name) => caches.delete(name)),
        ...files.map((path) => cache.delete(stored.get(path) ?? path)),
      ]);
      // On the first install, take the open page, so what it fetches next is stored.
      await self.clients.claim();
    })(),
  );
});

self.addEventListener('message', (event) => {
  if (event.data === 'skip-waiting') void self.skipWaiting();
  // A first visit's files fetched before this worker took the page.
  else if (Array.isArray(event.data?.loaded)) event.waitUntil(store(event.data.loaded));
});

async function store(urls: unknown[]): Promise<void> {
  const cache = await shared;
  const paths = urls.flatMap((url) => {
    const path = relative(String(url));
    return path && isHashed(path) ? [path] : [];
  });
  await Promise.allSettled(
    paths.map(async (path) => {
      if (!(await cache.match(scope + path))) await cache.add(request(path));
    }),
  );
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const path = relative(req.url);
  if (path === undefined) return;
  // Routes live in the hash, so every page is the one document.
  if (req.mode === 'navigate' && (path === '' || path === 'index.html')) {
    event.respondWith(cached(event, ''));
  } else if (shell.has(path) || path.startsWith('assets/')) {
    event.respondWith(cached(event, path));
  }
});

/**
 * The stored copy of `path`, else the network's. A hashed file of this
 * release is stored as it streams to the page, which can start compiling an
 * engine before it is all here. A tab still on the release before gets its
 * files from the shared cache, or the network.
 */
async function cached(event: FetchEvent, path: string): Promise<Response> {
  const cache = await cacheFor(path);
  // Any `assets/` file is looked up in the shared cache: the release before
  // has its own files there, which this release doesn't list.
  const hit =
    (await cache.match(scope + path)) ??
    (path.startsWith('assets/') ? await (await shared).match(scope + path) : undefined);
  if (hit) return hit;
  const response = await fetch(event.request);
  // Not a host's page served for a missing file.
  const page = response.headers.get('Content-Type')?.startsWith('text/html');
  if (response.ok && !page && isHashed(path))
    event.waitUntil(cache.put(scope + path, response.clone()));
  return response;
}
