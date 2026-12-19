/**
 * Public API of the render engine (ADR 0005). Features import only this
 * file. The worker and its WASM module, the largest download of the app,
 * load on the first call.
 */

import { EngineError } from '@/platform/errors';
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
  return pairs(await client.call('pageSizes', [file], [file]));
}

const pairs = (flat: Float32Array): [number, number][] =>
  Array.from({ length: flat.length / 2 }, (_, i) => [
    flat[2 * i] as number,
    flat[2 * i + 1] as number,
  ]);

/** A document kept open in the render worker, for thumbnails. */
export interface RenderDocument {
  /** Displayed size of every page in points, as `pageSizes` gives it. */
  pageSizes: [number, number][];
  /** Page `page` (0-based), `width` pixels wide (at most 1024). Rendered in the worker. */
  thumbnail(page: number, width: number): Promise<ImageBitmap>;
  /** Free the document in the worker. Pending thumbnails may still settle. */
  close(): void;
}

let nextDocument = 0;

/**
 * Open a document for thumbnails. The file goes to the worker by reference.
 * If the worker was replaced (after an idle minute, or a crash), the document
 * is opened again, once, for all the thumbnails waiting on it.
 */
export async function openDocument(file: Blob): Promise<RenderDocument> {
  const id = nextDocument++;
  let closed = false;
  let reopening: Promise<unknown> | undefined;
  const reopen = async () => {
    reopening ??= client.call('open', [id, file]).finally(() => {
      reopening = undefined;
    });
    await reopening;
    if (closed) {
      // Closed while reopening: the worker may hold it again.
      client.call('close', [id]).catch(() => {});
      throw new EngineError('cancelled', 'The document was closed.');
    }
  };
  const sizes = pairs(await client.call('open', [id, file]));
  return {
    pageSizes: sizes,
    async thumbnail(page, width) {
      try {
        return await client.call('thumbnail', [id, page, width]);
      } catch (error) {
        const lost =
          error instanceof EngineError && ['not_open', 'worker_crashed'].includes(error.code);
        if (closed || !lost) throw error;
        await reopen();
        return client.call('thumbnail', [id, page, width]);
      }
    },
    close() {
      closed = true;
      client.call('close', [id]).catch(() => {});
    },
  };
}

/**
 * Render pages as PNG, JPEG or WebP images: one page gives that image,
 * several give a ZIP. A newer call stops an unfinished one, which rejects
 * with code `cancelled`. The buffer is transferred.
 */
export function toImages(file: ArrayBuffer, options: ImageOptions): Promise<ImagesResult> {
  return client.call('toImages', [file, options], [file]);
}
