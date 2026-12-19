/**
 * Public API of the PDF engine. Features import only this file.
 * The worker and its WASM module load on the first call.
 */

import { EngineError } from '@/platform/errors';
import { createWorkerClient } from '@/platform/worker-rpc';
import type { PageLayout, PdfWorkerApi, SplitResult } from './worker';

export type { PageLayout, SplitResult };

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

/** Number of pages. The buffer is transferred. */
export function pageCount(file: ArrayBuffer): Promise<number> {
  return client.call('pageCount', [file], [file]);
}

/**
 * Split one PDF into a file per group of 0-based page indices. One group gives
 * that PDF; several give a ZIP with one entry per group, named by `names`
 * (one name per group). The buffer is transferred.
 */
export function split(
  file: ArrayBuffer,
  groups: number[][],
  names: string[],
): Promise<SplitResult> {
  if (names.length !== groups.length) {
    return Promise.reject(new EngineError('bad_request', 'Each part needs a file name.'));
  }
  return client.call('split', [file, groups, names], [file]);
}

/**
 * Turn page `i` clockwise by `turns[i]` quarter turns; pages past the end of
 * `turns` keep their rotation. The buffer is transferred.
 */
export function rotate(file: ArrayBuffer, turns: number[]): Promise<Uint8Array> {
  return client.call('rotate', [file, turns], [file]);
}

/**
 * One page per image, in order. JPEG and PNG are embedded without
 * re-encoding; other formats the browser can decode are stored losslessly.
 * The buffers are transferred.
 */
export function imagesToPdf(files: ArrayBuffer[], layout: PageLayout): Promise<Uint8Array> {
  return client.call('imagesToPdf', [files, layout], files);
}
