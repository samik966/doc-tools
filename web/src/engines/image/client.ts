/**
 * Public API of the image engine (ADR 0006): the browser's own image codecs,
 * run in a worker. Features import only this file.
 */

import { createWorkerClient, type Progress } from '@/platform/worker-rpc';
import type { ConvertOptions, ConvertResult, ImageFormat, ImageWorkerApi } from './worker';

export type { ConvertOptions, ConvertResult, ImageFormat };

const client = createWorkerClient<ImageWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'image-engine' }),
  // Frees the browser's decoder and canvas memory between uses.
  { idleMs: 60_000 },
);

/**
 * Convert images to PNG, JPEG or WebP: one image gives that image, several
 * give a ZIP. A newer call stops an unfinished one, which rejects with code
 * `cancelled`.
 */
export function convertImages(
  files: File[],
  options: ConvertOptions,
  onProgress?: Progress,
): Promise<ConvertResult> {
  return client.call('convert', [files, options], [], onProgress);
}
