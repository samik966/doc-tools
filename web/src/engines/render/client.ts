/**
 * Public API of the render engine (ADR 0005). Features import only this
 * file. The worker and its WASM module, the largest download of the app,
 * load on the first call.
 */

import { EngineError } from '@/platform/errors';
import { IMAGE_MIME } from '@/platform/image-encode';
import { inPoolOrOne, poolSize, slotsWithin } from '@/platform/pool';
import { type CallOptions, createWorkerClient, type WorkerClient } from '@/platform/worker-rpc';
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
 * Workers rendering one document's pages together (ADR 0027): the first is
 * the one thumbnails use; the others start on first use and end once idle.
 */
const pool = [
  client,
  ...Array.from({ length: poolSize() - 1 }, () =>
    createWorkerClient<RenderWorkerApi>(
      () =>
        new Worker(new URL('./worker.ts', import.meta.url), {
          type: 'module',
          name: 'render-engine',
        }),
      { idleMs: 60_000 },
    ),
  ),
];

/**
 * Workers for rendering a document of `bytes`: each holds its own copy and
 * the renderer's caches (measured at about twice as much again), and a page of `pagePixels`
 * twice over (in wasm memory and on a canvas, 4 bytes a pixel). As many as
 * fit the batch's memory: a large document or page gets one, as before.
 */
export function renderSlots(bytes: number, pagePixels: number, workers = pool.length): number {
  return slotsWithin(bytes * 3 + pagePixels * 8, undefined, workers);
}

/**
 * Render pages as PNG, JPEG or WebP images: one page gives that image,
 * several give a ZIP. The pages are spread over several workers, each with
 * the document open. The file goes to the workers by reference. Stops when
 * `call.signal` aborts, rejecting with code `cancelled`.
 */
export async function toImages(
  file: Blob,
  options: ImageOptions,
  call: CallOptions = {},
): Promise<ImagesResult> {
  const { format, dpi, pages, names, quality } = options;
  if (pages.length === 0 || names.length !== pages.length) {
    throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
  }
  const id = nextDocument++;
  const signal = call.signal;
  const opened = new Set<number>();
  const worker = (slot: number) => pool[slot] as WorkerClient<RenderWorkerApi>;
  const open = (slot: number) => {
    opened.add(slot);
    return worker(slot).call('open', [id, file], [], { signal, keep: true });
  };
  /** Close the document where it was opened; an ended worker (a cancel, a crash) holds nothing. */
  const closeAll = () => {
    for (const slot of opened) {
      if (worker(slot).alive())
        worker(slot)
          .call('close', [id])
          .catch(() => {});
    }
  };
  const render = (slots: number) =>
    inPoolOrOne(
      pages,
      slots,
      async (page, _, slot) => {
        if (!opened.has(slot)) {
          try {
            await open(slot);
          } catch (error) {
            // An extra worker's copy that can't be read, the browser being
            // short of memory for it: the batch goes on with one worker.
            if (slot > 0 && error instanceof EngineError && error.code === 'file_unreadable') {
              throw new EngineError('out_of_memory', error.message);
            }
            throw error;
          }
        }
        // Closing the document, once the batch is over, may end the worker for its memory.
        return worker(slot).call('image', [id, page, dpi, format, quality], [], {
          signal,
          keep: true,
        });
      },
      call,
      // The extra workers end, giving back their copies; the first closes
      // the document (it may hold documents for thumbnails) before the retry.
      async () => {
        for (const slot of opened) if (slot > 0) worker(slot).end();
        if (worker(0).alive())
          await worker(0)
            .call('close', [id])
            .catch(() => {});
        opened.clear();
      },
    );
  try {
    // The first worker's page sizes say how large the pages render.
    const sizes = await open(0);
    let pagePixels = 0;
    for (const page of pages) {
      const scale = dpi / 72;
      const w = (sizes[2 * page] ?? 0) * scale;
      const h = (sizes[2 * page + 1] ?? 0) * scale;
      pagePixels = Math.max(pagePixels, w * h);
    }
    const images = await render(renderSlots(file.size, pagePixels));
    const [only] = images;
    if (only && images.length === 1) return { data: only, mime: IMAGE_MIME[format] };
    const entries = images.map((data, i) => ({ name: names[i] as string, data }));
    return {
      data: await worker(0).call('zip', [entries], [], { signal }),
      mime: 'application/zip',
    };
  } finally {
    closeAll();
  }
}
