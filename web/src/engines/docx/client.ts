/**
 * Public API of the Word engine (ADR 0009). Features import only this file.
 * The worker, its WASM module and the fonts a document needs load on the first call.
 */

import { createWorkerClient } from '@/platform/worker-rpc';
import type { ConvertReport, ConvertResult, DocxWorkerApi } from './worker';

export type { ConvertReport, ConvertResult };

// Ended after a minute idle: layout memory never shrinks.
const client = createWorkerClient<DocxWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'docx-engine' }),
  { idleMs: 60_000 },
);

/**
 * Convert a Word document (.docx) to PDF with real, selectable text. Streams
 * are left uncompressed: pass the result through the PDF engine's
 * `compress`. The buffer is transferred.
 */
export function convert(file: ArrayBuffer): Promise<ConvertResult> {
  return client.call('convert', [file], [file]);
}
