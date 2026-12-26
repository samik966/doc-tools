/// <reference lib="webworker" />
/**
 * PDF to Word engine worker (ADR 0010): the engine gives the document's
 * parts, which are deflated by the browser's own compressor (but for JPEG
 * pictures) and zipped here. `word/document.xml`, hundreds of megabytes for
 * thousands of pages, is given a piece at a time and deflated as it comes,
 * so neither side holds it whole.
 */
import { loadOnce } from '@/platform/load-once';
import { exposeWorker } from '@/platform/worker-rpc';
import { deflatePieces, zipDeflated } from '@/platform/zip';
import init, * as wasm from './pkg/pdf-docx.js';

const load = loadOnce(init);

/** Bytes of `word/document.xml` the engine writes at a time. */
const PIECE = 1 << 20;

/** What the conversion couldn't carry over. */
export interface ConvertReport {
  pages: number;
  /** Pages that are a picture without text: scans, kept as pictures. */
  scanned: number;
  /** Characters whose font doesn't say what they are. */
  unknown: number;
  /** Characters not upright on the page, left out. */
  turned: number;
  /** Pictures drawn turned or skewed, left out. */
  skewed: number;
  /** Pictures in a form Word can't show or the engine doesn't read, left out. */
  unreadable: number;
  /** Pictures left out once the memory for one conversion's pictures was spent. */
  overBudget: number;
}

/** The engine's report keys, as `Document.report()` writes them. */
const KEYS: Record<string, keyof ConvertReport> = {
  pages: 'pages',
  scanned: 'scanned',
  unknown: 'unknown',
  turned: 'turned',
  skewed: 'skewed',
  unreadable: 'unreadable',
  over_budget: 'overBudget',
};

export interface ConvertResult {
  data: Uint8Array;
  report: ConvertReport;
}

/** Reads `Document.report()`'s tab-separated lines. */
function parseReport(text: string): ConvertReport {
  const report: ConvertReport = {
    pages: 0,
    scanned: 0,
    unknown: 0,
    turned: 0,
    skewed: 0,
    unreadable: 0,
    overBudget: 0,
  };
  for (const line of text.split('\n')) {
    const [key = '', value = ''] = line.split('\t');
    const field = KEYS[key];
    if (field) report[field] = Number(value);
  }
  return report;
}

const api = {
  async check(file: ArrayBuffer): Promise<void> {
    await load();
    wasm.check(new Uint8Array(file));
  },

  async convert(file: ArrayBuffer): Promise<ConvertResult> {
    await load();
    const document = new wasm.Document(new Uint8Array(file));
    try {
      const xml = await deflatePieces('word/document.xml', () => document.document(PIECE));
      const parts = document.names().split('\n');
      // JPEG pictures are compressed already: stored as they are.
      const entries = parts.map((name, i) => ({
        name,
        data: document.take(i),
        store: name.endsWith('.jpeg'),
      }));
      const report = parseReport(document.report());
      // After the package's own parts, as Word writes it.
      return {
        data: await zipDeflated([...entries.slice(0, 2), xml, ...entries.slice(2)]),
        report,
      };
    } finally {
      document.free();
    }
  },
};

export type PdfDocxWorkerApi = typeof api;
exposeWorker(api, { memory: () => load.loaded()?.memory });
