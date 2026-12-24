/**
 * Public API of the PDF to Word engine (ADR 0010). Features import only this
 * file. The worker and its WASM module load on the first call.
 */

import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
import type { ConvertReport, ConvertResult, PdfDocxWorkerApi } from './worker';

export type { ConvertReport, ConvertResult };

const client = createWorkerClient<PdfDocxWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), {
      type: 'module',
      name: 'pdf-docx-engine',
    }),
  { idleMs: 60_000 },
);

/** Whether a PDF opens for conversion: throws as `convert` would for a damaged or protected file. The buffer is transferred. */
export function check(file: ArrayBuffer): Promise<void> {
  return client.call('check', [file], [file]);
}

/** Convert a PDF to a Word document (.docx). The buffer is transferred. */
export function convert(file: ArrayBuffer, call?: CallOptions): Promise<ConvertResult> {
  return client.call('convert', [file], [file], call);
}
