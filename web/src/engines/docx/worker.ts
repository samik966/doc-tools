/// <reference lib="webworker" />
/**
 * Word engine worker (ADR 0009): asks the WASM engine which fonts a document
 * needs, downloads only those (same origin, cached by the browser), then
 * converts. Fonts never leave the site; documents never leave the device.
 */
import { EngineError } from '@/platform/errors';
import { exposeWorker } from '@/platform/worker-rpc';
import init, * as wasm from './pkg/docx.js';

let ready: Promise<unknown> | undefined;
const load = () => (ready ??= init());

/** Font file URLs by name, e.g. `carlito-bold` → hashed asset URL. */
const FONT_URLS = Object.fromEntries(
  Object.entries(
    import.meta.glob<string>('./fonts/*.woff', { query: '?url', import: 'default', eager: true }),
  ).map(([path, url]) => [path.slice('./fonts/'.length, -'.woff'.length), url]),
);

/** Downloads in this worker's lifetime; the HTTP cache keeps them across visits. */
const fonts = new Map<string, Promise<Uint8Array>>();

function font(name: string): Promise<Uint8Array> {
  let pending = fonts.get(name);
  if (!pending) {
    const url = FONT_URLS[name];
    if (!url)
      return Promise.reject(new EngineError('missing_font', `The font ${name} isn't available.`));
    pending = fetch(url)
      .then((response) => {
        if (!response.ok) throw new Error(String(response.status));
        return response.arrayBuffer();
      })
      .then((buffer) => new Uint8Array(buffer))
      .catch(() => {
        fonts.delete(name);
        throw new EngineError(
          'font_download',
          "The fonts for this document couldn't be downloaded. Check your connection and try again.",
        );
      });
    fonts.set(name, pending);
  }
  return pending;
}

/** What the conversion changed or left out. */
export interface ConvertReport {
  pages: number;
  /** Characters no bundled font has, drawn as empty boxes. */
  missing: number;
  pictures: number;
  /** Tables, shown as their cells' text in reading order. */
  tables: number;
  equations: number;
  footnotes: number;
  /** Fonts drawn with a replacement that isn't metric-compatible. */
  substitutions: { font: string; replacement: string }[];
}

export interface ConvertResult {
  data: Uint8Array;
  report: ConvertReport;
}

/**
 * Splits `convert`'s output: a u32 length, the PDF, then the report lines.
 * The PDF is copied into its own buffer (here, off the main thread) so it
 * can be transferred on to the PDF engine.
 */
function parse(out: Uint8Array): ConvertResult {
  const length = new DataView(out.buffer, out.byteOffset).getUint32(0, true);
  const data = out.slice(4, 4 + length);
  const report: ConvertReport = {
    pages: 0,
    missing: 0,
    pictures: 0,
    tables: 0,
    equations: 0,
    footnotes: 0,
    substitutions: [],
  };
  for (const line of new TextDecoder().decode(out.subarray(4 + length)).split('\n')) {
    const [key = '', a = '', b = ''] = line.split('\t');
    if (key === 'font') report.substitutions.push({ font: a, replacement: b });
    else if (key in report && key !== 'substitutions') {
      (report as unknown as Record<string, number>)[key] = Number(a);
    }
  }
  return { data, report };
}

const api = {
  async convert(file: ArrayBuffer): Promise<ConvertResult> {
    await load();
    const data = new Uint8Array(file);
    const names = wasm.fonts_needed(data).split('\n').filter(Boolean);
    const files = await Promise.all(names.map(font));
    const lengths = Uint32Array.from(files, (f) => f.byteLength);
    const joined = new Uint8Array(lengths.reduce((sum, n) => sum + n, 0));
    let offset = 0;
    for (const f of files) {
      joined.set(f, offset);
      offset += f.byteLength;
    }
    return parse(wasm.convert(data, joined, lengths));
  },
};

export type DocxWorkerApi = typeof api;
exposeWorker(api);
