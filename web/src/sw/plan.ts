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
  /**
   * The CJK font slices' folder (`assets/cjk-<hash>/`), named by a hash
   * over them all, or '': its files are stored once fetched, unlisted.
   */
  cjk: string;
}

const CJK = /^assets\/cjk-[\w-]+\//;

/** Whether `path` is a hashed file of the release: listed, or in its CJK folder. */
export const hashed = (build: Build, path: string, assets: ReadonlySet<string>) =>
  assets.has(path) || (build.cjk !== '' && path.startsWith(build.cjk));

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
  // CJK slices used before, by file name: fetched from the new folder.
  const slices = new Set<string>();
  for (const path of stored) {
    if (hashed(build, path, assets)) have.add(path);
    else if (CJK.test(path)) slices.add(path.replace(CJK, ''));
    else used.add(stem(path));
  }
  return {
    fetch: build.shell.filter((p) => !have.has(p)),
    refresh: [
      ...build.assets.filter((p) => !have.has(p) && !shell.has(p) && used.has(stem(p))),
      ...(build.cjk ? [...slices].map((name) => build.cjk + name).filter((p) => !have.has(p)) : []),
    ],
  };
}

/** A release's record, kept in its page cache once it has become active. */
export interface Release {
  activated: number;
  assets: string[];
  /** Its CJK folder; absent in releases from before there was one. */
  cjk?: string;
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
  const folders = [build.cjk, previous?.release.cjk ?? ''].filter((f) => f !== '');
  return {
    pages: earlier.map((e) => e.name).filter((name) => name !== previous?.name),
    files: stored.filter((path) => !keep.has(path) && !folders.some((f) => path.startsWith(f))),
  };
}
