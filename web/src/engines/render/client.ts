/**
 * Public API of the render engine (ADR 0005). Features import only this
 * file. The worker and its WASM module, the largest download of the app,
 * load on the first call.
 */

import { createWorkerClient } from '@/platform/worker-rpc';
import type { ImageFormat, ImageOptions, ImagesResult, RenderWorkerApi } from './worker';

export type { ImageFormat, ImageOptions, ImagesResult };

const client = createWorkerClient<RenderWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'render-engine' }),
  // Rendering grows wasm memory to the largest page drawn; it never shrinks.
  { idleMs: 60_000 },
);

/**
 * Displayed size of every page in points (1/72 inch), after rotation, as
 * `[width, height]` pairs. The buffer is transferred.
 */
export async function pageSizes(file: ArrayBuffer): Promise<[number, number][]> {
  const flat = await client.call('pageSizes', [file], [file]);
  return Array.from({ length: flat.length / 2 }, (_, i) => [
    flat[2 * i] as number,
    flat[2 * i + 1] as number,
  ]);
}

/**
 * Render pages as PNG, JPEG or WebP images: one page gives that image,
 * several give a ZIP. A newer call stops an unfinished one, which rejects
 * with code `cancelled`. The buffer is transferred.
 */
export function toImages(file: ArrayBuffer, options: ImageOptions): Promise<ImagesResult> {
  return client.call('toImages', [file, options], [file]);
}
