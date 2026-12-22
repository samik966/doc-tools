/**
 * What the service worker downloads: pure functions, so the rules can be
 * tested without a browser. Paths are relative to the app's scope: '' is
 * the page, `assets/…` are Vite's content-hashed files.
 */

/** One release, written into the service worker at build time (`vite/offline.ts`). */
export interface Build {
  /** Changes whenever any file of the release changes. */
  version: string;
  /** SHA-256 of the page, in hex: the install stores no other release's page. */
  page: string;
  /** Stored on install: the page, its scripts, styles, interface font, manifest and icons. */
  shell: string[];
  /** Every content-hashed file of the release: stored once fetched. */
  assets: string[];
}

/** A hashed file's name without its hash: `assets/pdf_bg-Ab1_cD-e.wasm` → `assets/pdf_bg.wasm`. */
export const stem = (path: string) => path.replace(/-[\w-]{8}(\.\w+)$/, '$1');

export interface Plan {
  /** Files the release needs: the install fails without them. */
  fetch: string[];
  /** New versions of files fetched on demand before, such as an engine: fetched if the network allows. */
  refresh: string[];
}

/**
 * What a release downloads at install, given the hashed files already
 * stored. A hashed file never changes, so one stored is kept as it is; a
 * file used before that has changed is downloaded now, so a tool that
 * worked offline keeps working after an update.
 */
export function plan(build: Build, stored: Iterable<string>): Plan {
  const assets = new Set(build.assets);
  const shell = new Set(build.shell);
  const have = new Set<string>();
  const used = new Set<string>();
  for (const path of stored) {
    if (assets.has(path)) have.add(path);
    else used.add(stem(path));
  }
  return {
    fetch: build.shell.filter((p) => !have.has(p)),
    refresh: build.assets.filter((p) => !have.has(p) && !shell.has(p) && used.has(stem(p))),
  };
}

/** A release's record, kept in its page cache once it has become active. */
export interface Release {
  activated: number;
  assets: string[];
}

/**
 * What a release just activated deletes: the page caches of every earlier
 * release but the one active until now, and the hashed files neither uses.
 * Tabs still running the release before keep finding its files.
 */
export function retire(
  build: Build,
  earlier: { name: string; release: Release | undefined }[],
  stored: string[],
): { pages: string[]; files: string[] } {
  let previous: { name: string; release: Release } | undefined;
  for (const { name, release } of earlier)
    if (release && release.activated > (previous?.release.activated ?? -1))
      previous = { name, release };
  const keep = new Set([...build.assets, ...(previous?.release.assets ?? [])]);
  return {
    pages: earlier.map((e) => e.name).filter((name) => name !== previous?.name),
    files: stored.filter((path) => !keep.has(path)),
  };
}
