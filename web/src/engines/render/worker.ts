/// <reference lib="webworker" />
/**
 * Render engine worker: the WASM renderer turns pages into pixels, and the
 * browser encodes them (`OffscreenCanvas.convertToBlob`). See ADR 0005.
 */
import { EngineError } from '@/platform/errors';
import { canvas2d, encodeCanvas, IMAGE_MIME, type ImageFormat } from '@/platform/image-encode';
import { exposeWorker } from '@/platform/worker-rpc';
import { zipBlobs } from '@/platform/zip';
import init, { type Bitmap, Document, type InitOutput } from './pkg/render.js';

let ready: Promise<InitOutput> | undefined;
let exports: InitOutput | undefined;
const load = async () => {
  ready ??= init();
  exports = await ready;
};
const memory = (): WebAssembly.Memory => {
  if (!exports) throw new EngineError('bad_request', "The engine isn't loaded.");
  return exports.memory;
};

export type { ImageFormat };

export interface ImageOptions {
  format: ImageFormat;
  /** Pixels per inch. */
  dpi: number;
  /** 0-based page indices, in output order. */
  pages: number[];
  /** One file name per page. */
  names: string[];
  /** 0–1, for JPEG and WebP. */
  quality?: number;
}

export interface ImagesResult {
  /** Stays a Blob end to end: the images are never copied into one buffer. */
  data: Blob;
  /** The image's type, or `application/zip` for several. */
  mime: string;
}

/** Encode opaque RGBA pixels. Frees the bitmap. */
async function encode(bitmap: Bitmap, format: ImageFormat, quality?: number): Promise<Blob> {
  const { width, height } = bitmap;
  try {
    let target: ReturnType<typeof canvas2d>;
    try {
      target = canvas2d(width, height);
      // A view into wasm memory, not a copy: putImageData copies it out
      // before any other wasm call can move or reuse it.
      const pixels = new Uint8ClampedArray(memory().buffer, bitmap.ptr(), bitmap.len());
      target.context.putImageData(new ImageData(pixels, width, height), 0, 0);
    } finally {
      bitmap.free();
    }
    return await encodeCanvas(target.canvas, format, quality);
  } catch (error) {
    // Here the fix is in the user's hands: a lower resolution.
    if (error instanceof EngineError && error.code !== 'too_large') throw error;
    throw new EngineError(
      'too_large',
      'The image is too large for this browser. Choose a lower resolution.',
    );
  }
}

/** Each toImages call takes a number; an older call stops at its next page. */
let latestJob = 0;

const api = {
  /** Displayed width and height of every page in points: [w0, h0, w1, h1, …]. */
  async pageSizes(file: ArrayBuffer): Promise<Float32Array> {
    await load();
    const doc = new Document(new Uint8Array(file));
    try {
      return doc.page_sizes();
    } finally {
      doc.free();
    }
  },

  /** Render pages to images, one page at a time to bound memory. */
  async toImages(file: ArrayBuffer, options: ImageOptions): Promise<ImagesResult> {
    const { format, dpi, pages, names, quality } = options;
    if (pages.length === 0 || names.length !== pages.length) {
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    }
    const job = ++latestJob;
    await load();
    const doc = new Document(new Uint8Array(file));
    try {
      const entries = [];
      for (const [i, page] of pages.entries()) {
        if (job !== latestJob)
          throw new EngineError('cancelled', 'A newer conversion replaced this one.');
        const data = await encode(doc.render(page, dpi / 72), format, quality);
        entries.push({ name: names[i] as string, data });
      }
      const [only] = entries;
      return only && entries.length === 1
        ? { data: only.data, mime: IMAGE_MIME[format] }
        : { data: await zipBlobs(entries), mime: 'application/zip' };
    } finally {
      doc.free();
    }
  },
};

export type RenderWorkerApi = typeof api;
exposeWorker(api);
