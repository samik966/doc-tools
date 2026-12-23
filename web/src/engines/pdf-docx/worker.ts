/// <reference lib="webworker" />
/**
 * PDF to Word engine worker (ADR 0010): the engine returns the document's
 * parts, which are deflated by the browser's own compressor (but for JPEG
 * pictures) and zipped here.
 */
import { loadOnce } from '@/platform/load-once';
import { exposeWorker } from '@/platform/worker-rpc';
import { zipDeflated } from '@/platform/zip';
import init, * as wasm from './pkg/pdf-docx.js';

let memory: WebAssembly.Memory | undefined;
const load = loadOnce(async () => {
  const exports = await init();
  memory = exports.memory;
  return exports;
});

/** What the conversion couldn't carry over. */
export interface ConvertReport {
  pages: number;
  /** Pages that are a picture without text: scans, kept as pictures. */
  scanned: number;
  /** Characters whose font doesn't say what they are. */
  unknown: number;
  /** Characters not upright on the page, left out. */
  turned: number;
  /** Pictures left out: turned, past the memory budget, or in a format the engine doesn't read. */
  pictures: number;
}

export interface ConvertResult {
  data: Uint8Array;
  report: ConvertReport;
}

/** Reads `Document.report()`'s tab-separated lines. */
function parseReport(text: string): ConvertReport {
  const report: ConvertReport = { pages: 0, scanned: 0, unknown: 0, turned: 0, pictures: 0 };
  for (const line of text.split('\n')) {
    const [key = '', value = ''] = line.split('\t');
    if (key in report) report[key as keyof ConvertReport] = Number(value);
  }
  return report;
}

const api = {
  async convert(file: ArrayBuffer): Promise<ConvertResult> {
    await load();
    const document = new wasm.Document(new Uint8Array(file));
    try {
      const parts = document.names().split('\n');
      // JPEG pictures are compressed already: stored as they are.
      const entries = parts.map((name, i) => ({
        name,
        data: document.take(i),
        store: name.endsWith('.jpeg'),
      }));
      const report = parseReport(document.report());
      return { data: await zipDeflated(entries), report };
    } finally {
      document.free();
    }
  },
};

export type PdfDocxWorkerApi = typeof api;
exposeWorker(api, { heldBytes: () => memory?.buffer.byteLength ?? 0 });
