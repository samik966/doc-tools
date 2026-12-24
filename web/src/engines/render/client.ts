/**
 * Public API of the render engine (ADR 0005). Features import only this
 * file. The worker and its WASM module, the largest download of the app,
 * load on the first call.
 */

import { EngineError } from '@/platform/errors';
import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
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
  /**
   * Page `page` (0-based), `width` pixels wide (at most 1024), rendered in the
   * worker. The newest request is served first; an aborted request that hasn't
   * started is dropped and rejects with code `cancelled`.
   */
  thumbnail(page: number, width: number, signal?: AbortSignal): Promise<ImageBitmap>;
  /** Free the document in the worker. Queued thumbnails reject with `cancelled`. */
  close(): void;
}

let nextDocument = 0;

/**
 * Renders the worker works on at once. Two keep it busy between requests;
 * the rest wait in the queue, where newer requests can overtake them.
 */
const IN_FLIGHT = 2;

interface Request {
  page: number;
  width: number;
  resolve: (bitmap: ImageBitmap) => void;
  reject: (error: Error) => void;
}

const cancelled = () => new EngineError('cancelled', 'The thumbnail is no longer needed.');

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
      throw cancelled();
    }
  };
  const render = async (page: number, width: number) => {
    try {
      return await client.call('thumbnail', [id, page, width]);
    } catch (error) {
      const lost =
        error instanceof EngineError &&
        ['not_open', 'worker_crashed', 'interrupted'].includes(error.code);
      if (closed || !lost) throw error;
      await reopen();
      return client.call('thumbnail', [id, page, width]);
    }
  };

  // Newest last: a fast scroll asks for many pages, and the ones in view now matter most.
  const queue: Request[] = [];
  let running = 0;
  const pump = () => {
    while (running < IN_FLIGHT) {
      const next = queue.pop();
      if (!next) return;
      running++;
      render(next.page, next.width)
        .then(next.resolve, next.reject)
        .finally(() => {
          running--;
          pump();
        });
    }
  };

  const sizes = pairs(await client.call('open', [id, file]));
  return {
    pageSizes: sizes,
    thumbnail(page, width, signal) {
      return new Promise((resolve, reject) => {
        if (closed || signal?.aborted) return reject(cancelled());
        const request = { page, width, resolve, reject };
        queue.push(request);
        signal?.addEventListener(
          'abort',
          () => {
            const at = queue.indexOf(request);
            if (at === -1) return; // Already rendering: it settles normally.
            queue.splice(at, 1);
            reject(cancelled());
          },
          { once: true },
        );
        pump();
      });
    },
    close() {
      closed = true;
      for (const request of queue.splice(0)) request.reject(cancelled());
      client.call('close', [id]).catch(() => {});
    },
  };
}

/**
 * Render pages as PNG, JPEG or WebP images: one page gives that image,
 * several give a ZIP. Stops when `call.signal` aborts, rejecting with code
 * `cancelled`. The buffer is transferred.
 */
export function toImages(
  file: ArrayBuffer,
  options: ImageOptions,
  call?: CallOptions,
): Promise<ImagesResult> {
  return client.call('toImages', [file, options], [file], call);
}
