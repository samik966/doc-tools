/// <reference lib="webworker" />
/**
 * Word engine worker (ADR 0009): reads the document once, asks which fonts it
 * needs, downloads only those (same origin, cached by the browser), then
 * renders. Fonts never leave the site; documents never leave the device.
 */
import { concat } from '@/platform/concat';
import { EngineError } from '@/platform/errors';
import { imageSamples } from '@/platform/image-samples';
import { loadOnce } from '@/platform/load-once';
import { exposeWorker } from '@/platform/worker-rpc';
import init, * as wasm from './pkg/docx.js';

let memory: WebAssembly.Memory | undefined;
const load = loadOnce(async () => {
  const exports = await init();
  memory = exports.memory;
  return exports;
});

/** Font file URLs by name, e.g. `carlito-bold` → hashed asset URL. */
const FONT_URLS = Object.fromEntries(
  Object.entries(
    import.meta.glob<string>('./fonts/*.woff', { query: '?url', import: 'default', eager: true }),
  ).map(([path, url]) => [path.slice('./fonts/'.length, -'.woff'.length), url]),
);

/** A stalled download fails instead of holding the conversion (and the worker) open. */
const FONT_TIMEOUT_MS = 30_000;

/** Downloads in this worker's lifetime; the HTTP cache keeps them across visits. */
const fonts = new Map<string, Promise<Uint8Array>>();

function font(name: string): Promise<Uint8Array> {
  let pending = fonts.get(name);
  if (!pending) {
    const url = FONT_URLS[name];
    if (!url)
      return Promise.reject(new EngineError('missing_font', `The font ${name} isn't available.`));
    pending = fetch(url, { signal: AbortSignal.timeout(FONT_TIMEOUT_MS) })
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
  /** Pictures left out: charts, shapes, or images no decoder reads (EMF, WMF). */
  pictures: number;
  equations: number;
  /** Footnote and endnote references whose note the file lacks. */
  footnotes: number;
  /** List labels in a number format the engine lacks, written as decimal. */
  numberFormats: number;
  /** Fonts drawn with a replacement that isn't metric-compatible. */
  substitutions: { font: string; replacement: string }[];
}

export interface ConvertResult {
  data: Uint8Array;
  report: ConvertReport;
}

/** Reads `Conversion.report()`'s tab-separated lines. */
function parseReport(text: string): ConvertReport {
  const report: ConvertReport = {
    pages: 0,
    missing: 0,
    pictures: 0,
    equations: 0,
    footnotes: 0,
    numberFormats: 0,
    substitutions: [],
  };
  for (const line of text.split('\n')) {
    const [key = '', a = '', b = ''] = line.split('\t');
    if (key === 'font') report.substitutions.push({ font: a, replacement: b });
    else if (key in report && key !== 'substitutions') {
      (report as unknown as Record<string, number>)[key] = Number(a);
    }
  }
  return report;
}

/**
 * Decode, with the browser's own decoders, the images PDF can't hold as
 * they are. One the browser can't read either is left out and reported.
 */
async function decodeImages(conversion: wasm.Conversion): Promise<void> {
  for (const index of conversion.undecoded()) {
    try {
      const { width, height, rgb, alpha } = await imageSamples(conversion.image(index));
      conversion.decoded(index, width, height, rgb, alpha);
    } catch {
      // Not a format this browser decodes.
    }
  }
}

const api = {
  async convert(file: ArrayBuffer): Promise<ConvertResult> {
    await load();
    const conversion = new wasm.Conversion(new Uint8Array(file));
    try {
      const names = conversion.fonts().split('\n').filter(Boolean);
      const [files] = await Promise.all([Promise.all(names.map(font)), decodeImages(conversion)]);
      const fonts = concat(files);
      // The PDF comes out in its own, exactly sized buffer: transferable as is.
      const data = conversion.render(fonts.data, fonts.lengths);
      return { data, report: parseReport(conversion.report()) };
    } finally {
      conversion.free();
    }
  },

  /**
   * Fetch the fonts for Latin text that no document has needed yet, so that
   * the service worker stores them and Word to PDF works offline for any
   * such document (ADR 0011). Fonts for other scripts stay on demand.
   */
  async storeFonts(): Promise<void> {
    const base = Object.entries(FONT_URLS).filter(([name]) => !name.endsWith('-ext'));
    await Promise.allSettled(
      base
        .filter(([name]) => !fonts.has(name))
        .map(([, url]) => fetch(url).then((response) => response.body?.cancel())),
    );
  },
};

export type DocxWorkerApi = typeof api;
exposeWorker(api, { heldBytes: () => memory?.buffer.byteLength ?? 0 });
