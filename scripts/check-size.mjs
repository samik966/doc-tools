// Fails when a built file exceeds its budget (web/size-budget.json): gzip bytes, or served bytes for fonts and images.
// Initial = what the home page downloads; lazy = tool chunks; plus workers, the service worker, wasm, fonts and images.
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';

const web = join(import.meta.dirname, '..', 'web');
const dist = join(web, 'dist');
const budget = JSON.parse(readFileSync(join(web, 'size-budget.json'), 'utf8'));
const manifest = JSON.parse(readFileSync(join(dist, '.vite', 'manifest.json'), 'utf8'));
const gz = (file) => gzipSync(readFileSync(join(dist, file)), { level: 9 }).length;

// Walk static imports from the entry: everything reached is downloaded up front.
const initial = new Set();
const visit = (key) => {
  const chunk = manifest[key];
  if (!chunk || initial.has(chunk.file)) return;
  initial.add(chunk.file);
  for (const css of chunk.css ?? []) initial.add(css);
  for (const dep of chunk.imports ?? []) visit(dep);
};
// The service worker is an entry too, but runs apart from the page.
const SW = 'sw.js';
for (const [key, chunk] of Object.entries(manifest)) if (chunk.isEntry && chunk.file !== SW) visit(key);

const rows = [];
// Fonts and raster images are compressed already: count their bytes as served.
const served = /\.(woff2?|webp|avif|png|jpe?g|gif)$/;
const size = (file) => (served.test(file) ? statSync(join(dist, file)).size : gz(file));
const check = (label, files, limit) => {
  const total = files.reduce((sum, f) => sum + size(f), 0);
  rows.push({ label, size: total, limit, ok: total <= limit });
};

const assets = readdirSync(join(dist, 'assets')).map((f) => `assets/${f}`);
check(SW, [SW], budget.serviceWorker);
const initialFiles = [...initial];
check('initial JS', initialFiles.filter((f) => f.endsWith('.js')), budget.initialJs);
check('initial CSS', initialFiles.filter((f) => f.endsWith('.css')), budget.initialCss);
// The latin subset is fetched by every page; other subsets only when their characters appear.
const initialFont = assets.filter((f) => /-latin-wght-[^/]+\.woff2$/.test(f));
check('initial font', initialFont, budget.font);
for (const f of assets) {
  if (initial.has(f) || initialFont.includes(f)) continue;
  if (f.endsWith('.wasm')) {
    // One budget per engine: assets/<engine>_bg-<hash>.wasm
    const engine = /\/([\w-]+?)_bg-[^/]+\.wasm$/.exec(f)?.[1] ?? '';
    const limit = budget.wasm[engine];
    if (limit === undefined) {
      console.error(`No wasm budget for engine "${engine}" (${f}) in web/size-budget.json.`);
      process.exit(1);
    }
    check(f, [f], limit);
  }
  else if (/\/worker-[^/]+\.js$/.test(f)) check(f, [f], budget.worker);
  else if (f.endsWith('.woff2')) check(f, [f], budget.font);
  // Fonts embedded into converted documents, fetched by the Word engine as needed.
  else if (f.endsWith('.woff')) check(f, [f], budget.documentFont);
  else if (/\.(webp|avif|png|jpe?g|gif|svg)$/.test(f)) check(f, [f], budget.image);
  else if (f.endsWith('.js') || f.endsWith('.css')) check(f, [f], budget.lazyChunk);
}

// CJK font slices (vite/cjk-fonts.ts), fetched a few at a time by the text they draw: the largest.
for (const folder of assets.filter((f) => /^assets\/cjk-[\w-]+$/.test(f))) {
  const slices = readdirSync(join(dist, folder)).map((f) => `${folder}/${f}`);
  const largest = slices.reduce((a, b) => (size(b) > size(a) ? b : a));
  check(`${largest} (largest of ${slices.length} CJK slices)`, [largest], budget.cjkSlice);
}

const kb = (n) => `${(n / 1024).toFixed(1)} KB`.padStart(9);
for (const r of rows) console.log(`${r.ok ? '✓' : '✗'} ${kb(r.size)} / ${kb(r.limit)}  ${r.label}`);
const failed = rows.filter((r) => !r.ok);
if (failed.length) {
  console.error(`\n${failed.length} file(s) over budget.`);
  process.exit(1);
}
