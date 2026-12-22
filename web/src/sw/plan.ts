/**
 * What the service worker keeps: pure functions, so the rules can be tested
 * without a browser. Paths are relative to the app's scope: '' is the page,
 * `assets/…` are Vite's content-hashed files.
 */

/** One release, written into the service worker at build time (`vite/offline.ts`). */
export interface Build {
  /** Changes whenever any file of the release changes. */
  version: string;
  /** Stored on install: the page, its scripts, styles, interface font, manifest and icons. */
  shell: string[];
  /** Every content-hashed file of the release: stored once fetched. */
  assets: string[];
}

/** A hashed file's name without its hash: `assets/pdf_bg-Ab1_cD-e.wasm` → `assets/pdf_bg.wasm`. */
export const stem = (path: string) => path.replace(/-[\w-]{8}(\.\w+)$/, '$1');

export interface Plan {
  /** Unchanged files to copy from the earlier caches. */
  copy: string[];
  /** Files the release needs: the install fails without them. */
  fetch: string[];
  /** New versions of files fetched on demand before, such as an engine: fetched if the network allows. */
  refresh: string[];
}

/**
 * How a release fills its cache, given the paths the earlier releases cached.
 * A hashed file that is in both is copied, not downloaded again; a file used
 * before that has changed is downloaded now, so a tool that worked offline
 * keeps working after an update.
 */
export function plan(build: Build, cached: Iterable<string>): Plan {
  const assets = new Set(build.assets);
  const shell = new Set(build.shell);
  const copy: string[] = [];
  const used = new Set<string>();
  for (const path of cached) {
    if (assets.has(path)) copy.push(path);
    else used.add(stem(path));
  }
  const copied = new Set(copy);
  return {
    copy,
    fetch: build.shell.filter((p) => !copied.has(p)),
    refresh: build.assets.filter((p) => !copied.has(p) && !shell.has(p) && used.has(stem(p))),
  };
}
