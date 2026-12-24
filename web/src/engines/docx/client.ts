/**
 * Public API of the Word engine (ADR 0009). Features import only this file.
 * The worker, its WASM module and the fonts a document needs load on the first call.
 */

import { storesOffline } from '@/platform/offline';
import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
import type { ConvertReport, ConvertResult, DocxWorkerApi } from './worker';

export type { ConvertReport, ConvertResult };

// Ended after a minute idle: layout memory never shrinks.
const client = createWorkerClient<DocxWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'docx-engine' }),
  { idleMs: 60_000 },
);

/** The fonts for offline use are fetched once per page load. */
let fontsStored = false;

/**
 * Convert a Word document (.docx) to PDF with real, selectable text. Streams
 * are left uncompressed: pass the result through the PDF engine's
 * `compress`. The buffer is transferred.
 */
export async function convert(file: ArrayBuffer, call?: CallOptions): Promise<ConvertResult> {
  const result = await client.call('convert', [file], [file], call);
  if (!fontsStored && storesOffline()) {
    fontsStored = true;
    void client.call('storeFonts', []).catch(() => {
      // Stopped with its worker, say: try again after the next conversion.
      fontsStored = false;
    });
  }
  return result;
}
