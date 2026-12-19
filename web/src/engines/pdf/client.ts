/**
 * Public API of the PDF engine. Features import only this file.
 * The worker and its WASM module load on the first call.
 */
import { createWorkerClient } from '@/platform/worker-rpc';
import type { PdfWorkerApi } from './worker';

const client = createWorkerClient<PdfWorkerApi>(
  () => new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'pdf-engine' }),
);

/**
 * Merge PDFs in the given order. The input buffers are transferred to the
 * worker (they become unusable here), so pass fresh ones, e.g. from `file.arrayBuffer()`.
 */
export function merge(files: ArrayBuffer[]): Promise<Uint8Array> {
  return client.call('merge', [files], files);
}
