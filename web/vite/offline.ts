import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import type { Plugin, ResolvedConfig } from 'vite';
import { type Build, stem } from '../src/sw/plan.ts';

const ENTRY = 'src/sw/sw.ts';
const OUT = 'sw.js';
const CJK = /^assets\/cjk-[\w-]+\//;

/**
 * Builds the service worker (`src/sw/sw.ts`) as `sw.js` at the root of the
 * site, where its scope covers the app, and prepends the release's file
 * list. ADR 0011.
 *
 * The shell is the page, every script and stylesheet, the interface font
 * and the manifest with its icons: about 190 KB, enough to open any tool.
 * Engines, document fonts and pictures are stored on first use. The CJK
 * font slices (`vite/cjk-fonts.ts`) are named by their folder alone.
 */
export function offline(): Plugin {
  let config: ResolvedConfig;
  return {
    name: 'offline',
    apply: 'build',
    configResolved(resolved) {
      config = resolved;
    },
    buildStart() {
      this.emitFile({ type: 'chunk', id: ENTRY, fileName: OUT });
    },
    generateBundle: {
      order: 'post',
      handler(_, bundle) {
        const sw = bundle[OUT];
        if (sw?.type !== 'chunk' || sw.imports.length > 0)
          this.error(`${OUT} must be a single classic script.`);
        const files = Object.keys(bundle).filter((f) => f !== OUT && !f.startsWith('.vite/'));
        // The page is in the version: run after Vite has written it.
        if (!files.includes('index.html')) this.error('index.html is not in the bundle yet.');
        const cjk = files.find((f) => CJK.test(f))?.replace(/[^/]+$/, '') ?? '';
        const assets = files.filter((f) => f.startsWith('assets/') && !CJK.test(f)).sort();
        const icons = readdirSync(`${config.publicDir}/icons`).map((f) => `icons/${f}`);
        const shell = [
          '',
          'manifest.webmanifest',
          ...icons.sort(),
          ...assets.filter((f) => /\.(js|css|woff2)$/.test(f)),
        ];
        // Files stored on demand are matched across releases by name: names must be unique.
        const lazy = assets.filter((f) => !shell.includes(f)).map(stem);
        const twice = lazy.find((s, i) => lazy.indexOf(s) !== i);
        if (twice) this.error(`Two files stored on demand share the name ${twice}.`);

        const hash = createHash('sha256');
        for (const f of files.sort()) {
          const out = bundle[f];
          // A CJK slice's folder is named by their hash already.
          if (CJK.test(f)) hash.update(f);
          else hash.update(f).update(out?.type === 'chunk' ? out.code : (out?.source ?? ''));
        }
        for (const f of ['manifest.webmanifest', ...icons])
          hash.update(f).update(readFileSync(`${config.publicDir}/${f}`));
        const html = bundle['index.html'];
        const page = createHash('sha256')
          .update(html?.type === 'asset' ? html.source : '')
          .digest('hex');
        const build: Build = { version: hash.digest('hex').slice(0, 12), page, shell, assets, cjk };
        sw.code = `const BUILD=${JSON.stringify(build)};\n${sw.code}`;
      },
    },
  };
}
