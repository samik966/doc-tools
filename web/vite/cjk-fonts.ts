import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Plugin } from 'vite';

/** Where `scripts/cut-cjk.py` writes the slices, relative to `web/`; not committed. */
const SOURCE = 'fonts-cjk';
const NAME = /^cjk-(regular|bold)-([0-9a-f]+)\.woff$/;

/** Slice numbers as hex runs, e.g. `22,5d-60`. */
function runs(slices: number[]): string {
  const out: [number, number][] = [];
  for (const n of slices) {
    const last = out.at(-1);
    if (last && last[1] === n - 1) last[1] = n;
    else out.push([n, n]);
  }
  return out
    .map(([a, b]) => (a === b ? a.toString(16) : `${a.toString(16)}-${b.toString(16)}`))
    .join(',');
}

/**
 * Bundles the CJK font slices (ADR 0022) as `assets/cjk-<hash>/<name>.woff`.
 * Defines `__CJK_FONTS__` as that folder, from which `platform/fonts.ts`
 * builds a slice's URL by its name, and `__CJK_SLICES__` as the slices
 * built (the same for both weights), for `platform/cjk-slices.ts`: no list
 * of 1,400 files ships in a script. With no slices cut both are '', and CJK
 * text is reported as text the fonts can't show.
 *
 * The folder's files stay out of the service worker's file list
 * (`vite/offline.ts`): it stores those fetched, by the folder.
 */
export function cjkFonts(): Plugin {
  let files: string[] = [];
  let dir = '';
  let folder = '';
  let build = false;
  return {
    name: 'cjk-fonts',
    config(user, { command }) {
      build = command === 'build';
      dir = join(user.root ?? process.cwd(), SOURCE);
      files = existsSync(dir)
        ? readdirSync(dir)
            .filter((f) => NAME.test(f))
            .sort()
        : [];
      const slices = [...new Set(files.map((f) => Number.parseInt(NAME.exec(f)?.[2] ?? '', 16)))];
      if (files.length > 0) {
        // Over names and contents in a build; the dev server needs no more than names.
        const hash = createHash('sha256');
        for (const f of files) {
          hash.update(f);
          if (build) hash.update(readFileSync(join(dir, f)));
        }
        folder = `assets/cjk-${hash.digest('base64url').slice(0, 8)}/`;
      }
      const slicesBuilt = runs(slices.sort((a, b) => a - b));
      return {
        define: {
          __CJK_FONTS__: JSON.stringify(folder),
          __CJK_SLICES__: JSON.stringify(folder ? slicesBuilt : ''),
        },
      };
    },
    configureServer(server) {
      const prefix = `${server.config.base}${folder}`;
      server.middlewares.use((req, res, next) => {
        const name = folder && req.url?.startsWith(prefix) ? req.url.slice(prefix.length) : '';
        if (!files.includes(name)) return next();
        res.setHeader('Content-Type', 'font/woff');
        res.end(readFileSync(join(dir, name)));
      });
    },
    buildStart() {
      if (!build) return;
      for (const f of files)
        this.emitFile({ type: 'asset', fileName: folder + f, source: readFileSync(join(dir, f)) });
    },
  };
}
