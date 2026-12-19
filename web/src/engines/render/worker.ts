/// <reference lib="webworker" />
/**
 * Render engine worker: the WASM renderer turns pages into pixels, and the
 * browser encodes them (`OffscreenCanvas.convertToBlob`). See ADR 0005.
 */
import { EngineError } from '@/platform/errors';
import { exposeWorker } from '@/platform/worker-rpc';
import { zip } from '@/platform/zip';
import init, { type Bitmap, Document } from './pkg/render.js';

let ready: Promise<unknown> | undefined;
const load = () => (ready ??= init());

const MIME = { png: 'image/png', jpeg: 'image/jpeg', webp: 'image/webp' } as const;
export type ImageFormat = keyof typeof MIME;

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
  data: Uint8Array;
  /** The image's type, or `application/zip` for several. */
  mime: string;
}

const tooLarge = () =>
  new EngineError(
    'too_large',
    'The image is too large for this browser. Choose a lower resolution.',
  );

/** Encode opaque RGBA pixels. Frees the bitmap. */
async function encode(bitmap: Bitmap, format: ImageFormat, quality?: number): Promise<Uint8Array> {
  const { width, height } = bitmap;
  const rgba = bitmap.take_rgba();
  bitmap.free();
  let blob: Blob;
  try {
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext('2d');
    if (!context) throw tooLarge();
    const pixels = new Uint8ClampedArray(rgba.buffer as ArrayBuffer, rgba.byteOffset, rgba.length);
    context.putImageData(new ImageData(pixels, width, height), 0, 0);
    blob = await canvas.convertToBlob(
      quality === undefined ? { type: MIME[format] } : { type: MIME[format], quality },
    );
  } catch (error) {
    throw error instanceof EngineError ? error : tooLarge();
  }
  // Browsers fall back to PNG for a type they can't encode.
  if (blob.type !== MIME[format]) {
    throw new EngineError(
      'unsupported_format',
      `This browser can't save ${format.toUpperCase()} images. Choose PNG.`,
    );
  }
  return new Uint8Array(await blob.arrayBuffer());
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
        ? { data: only.data, mime: MIME[format] }
        : { data: zip(entries), mime: 'application/zip' };
    } finally {
      doc.free();
    }
  },
};

export type RenderWorkerApi = typeof api;
exposeWorker(api);
