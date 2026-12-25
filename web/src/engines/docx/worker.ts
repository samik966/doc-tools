/// <reference lib="webworker" />
/**
 * Word engine worker (ADR 0009): reads the document once, asks which fonts it
 * needs, downloads only those (same origin, cached by the browser), then
 * renders. Fonts never leave the site; documents never leave the device.
 */
import { concat } from '@/platform/concat';
import { FONT_URLS, fetchFont, fontRequested } from '@/platform/fonts';
import { imageSamples } from '@/platform/image-samples';
import { loadOnce } from '@/platform/load-once';
import { exposeWorker } from '@/platform/worker-rpc';
import init, * as wasm from './pkg/docx.js';

const load = loadOnce(init);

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

/** The Latin files of the faces Word to PDF uses; not the stamps' script fonts. */
const DOCX_FONT = /^(carlito|caladea|liberation-(sans|serif|mono))-[a-z-]+(?<!-ext)$/;

const api = {
  async convert(file: ArrayBuffer): Promise<ConvertResult> {
    await load();
    const conversion = new wasm.Conversion(new Uint8Array(file));
    try {
      const names = conversion.fonts().split('\n').filter(Boolean);
      const [files] = await Promise.all([
        Promise.all(names.map(fetchFont)),
        decodeImages(conversion),
      ]);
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
    const base = Object.entries(FONT_URLS).filter(([name]) => DOCX_FONT.test(name));
    await Promise.allSettled(
      base
        .filter(([name]) => !fontRequested(name))
        .map(([, url]) => fetch(url).then((response) => response.body?.cancel())),
    );
  },
};

export type DocxWorkerApi = typeof api;
exposeWorker(api, { memory: () => load.loaded()?.memory });
