import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import type { ServerResponse } from 'node:http';
import { join } from 'node:path';
import type { Plugin } from 'vite';

/** Where `scripts/cut-cjk.py` writes the slices, relative to `web/`; not committed. */
const SOURCE = 'fonts-cjk';

/**
 * Bundles the CJK font slices (ADR 0022) as `assets/cjk-<hash>/<name>.woff`,
 * the hash taken over all of them, and defines `__CJK_FONTS__` as that
 * folder: `platform/fonts.ts` builds a slice's URL from its name, so no
 * list of 1,400 files ships in a script. With no slices cut it is '', and
 * CJK text is reported as text the fonts can't show.
 *
 * The folder's files stay out of the service worker's file list
 * (`vite/offline.ts`): it stores those fetched, by the folder.
 */
function notFound(res: ServerResponse): void {
  res.statusCode = 404;
  res.end();
}

export function cjkFonts(): Plugin {
  let files: string[] = [];
  let dir = '';
  let folder = '';
  return {
    name: 'cjk-fonts',
    config(user) {
      dir = join(user.root ?? process.cwd(), SOURCE);
      files = existsSync(dir)
        ? readdirSync(dir)
            .filter((f) => f.endsWith('.woff'))
            .sort()
        : [];
      if (files.length > 0) {
        const hash = createHash('sha256');
        for (const f of files) hash.update(f).update(readFileSync(join(dir, f)));
        folder = `assets/cjk-${hash.digest('base64url').slice(0, 8)}/`;
      }
      return { define: { __CJK_FONTS__: JSON.stringify(folder) } };
    },
    configureServer(server) {
      const prefix = `${server.config.base}${folder}`;
      server.middlewares.use((req, res, next) => {
        if (!folder || !req.url?.startsWith(prefix)) return next();
        const name = req.url.slice(prefix.length);
        // A slice that wasn't built is a 404, as on the site: not the page.
        if (!files.includes(name)) return notFound(res);
        res.setHeader('Content-Type', 'font/woff');
        res.end(readFileSync(join(dir, name)));
      });
    },
    configurePreviewServer(server) {
      const prefix = `${server.config.base}${folder}`;
      server.middlewares.use((req, res, next) => {
        const name = folder && req.url?.startsWith(prefix) ? req.url.slice(prefix.length) : '';
        // Built slices are served from dist; others aren't the page either.
        if (name && !files.includes(name)) return notFound(res);
        next();
      });
    },
    buildStart() {
      for (const f of files)
        this.emitFile({ type: 'asset', fileName: folder + f, source: readFileSync(join(dir, f)) });
    },
  };
}
