/// <reference lib="webworker" />
/**
 * Render engine worker: the WASM renderer turns pages into pixels, and the
 * browser encodes them (`OffscreenCanvas.convertToBlob`). See ADR 0005.
 */
import { EngineError } from '@/platform/errors';
import { canvas2d, encodeCanvas, IMAGE_MIME, type ImageFormat } from '@/platform/image-encode';
import { loadOnce } from '@/platform/load-once';
import { exposeWorker, type Progress } from '@/platform/worker-rpc';
import { zipBlobs } from '@/platform/zip';
import init, { type Bitmap, Document, type InitOutput } from './pkg/render.js';

const init_ = loadOnce(init);
let exports: InitOutput | undefined;
const load = async () => {
  exports = await init_();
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

const tooLarge = () =>
  new EngineError(
    'too_large',
    'The image is too large for this browser. Choose a lower resolution.',
  );

/** Size failures when saving images are fixed by a lower resolution: say so. */
const withHint = (error: unknown) =>
  error instanceof EngineError && error.code !== 'too_large' ? error : tooLarge();

/** Copy opaque RGBA pixels onto a canvas. Frees the bitmap. */
function toCanvas(bitmap: Bitmap): OffscreenCanvas {
  const { width, height } = bitmap;
  try {
    const { canvas, context } = canvas2d(width, height);
    // A view into wasm memory, not a copy: putImageData copies it out
    // before any other wasm call can move or reuse it.
    const pixels = new Uint8ClampedArray(memory().buffer, bitmap.ptr(), bitmap.len());
    context.putImageData(new ImageData(pixels, width, height), 0, 0);
    return canvas;
  } finally {
    bitmap.free();
  }
}

async function encode(bitmap: Bitmap, format: ImageFormat, quality?: number): Promise<Blob> {
  try {
    return await encodeCanvas(toCanvas(bitmap), format, quality);
  } catch (error) {
    throw withHint(error);
  }
}

/** Documents kept open for thumbnails, by the client's id. */
const open = new Map<number, { doc: Document; sizes: Float32Array }>();

/** Widest thumbnail served, in pixels. */
const MAX_THUMBNAIL = 1024;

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

  /**
   * Open a document for thumbnails, replacing any open under `id`. The file
   * arrives by reference and is read here. Returns the page sizes, as `pageSizes`.
   */
  async open(id: number, file: Blob): Promise<Float32Array> {
    await load();
    const doc = new Document(new Uint8Array(await file.arrayBuffer()));
    const sizes = doc.page_sizes();
    open.get(id)?.doc.free();
    open.set(id, { doc, sizes });
    return sizes;
  },

  /** Render page `page` of an open document, `width` pixels wide. */
  async thumbnail(id: number, page: number, width: number): Promise<ImageBitmap> {
    const entry = open.get(id);
    if (!entry) throw new EngineError('not_open', 'The document is no longer open.');
    const points = Number.isInteger(page) && page >= 0 ? entry.sizes[2 * page] : undefined;
    if (!(points && points > 0) || !(width >= 1 && width <= MAX_THUMBNAIL)) {
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    }
    return toCanvas(entry.doc.render(page, width / points)).transferToImageBitmap();
  },

  /** Close a document opened with `open`. */
  async close(id: number): Promise<void> {
    open.get(id)?.doc.free();
    open.delete(id);
  },

  /** Render pages to images, encoding one page while the next renders, to bound memory. */
  async toImages(
    file: ArrayBuffer,
    options: ImageOptions,
    progress?: Progress,
  ): Promise<ImagesResult> {
    const { format, dpi, pages, names, quality } = options;
    if (pages.length === 0 || names.length !== pages.length) {
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    }
    const job = ++latestJob;
    await load();
    const doc = new Document(new Uint8Array(file));
    try {
      const entries: { name: string; data: Blob }[] = [];
      // The browser encodes one page while the next renders: `encode` copies
      // the pixels out before it awaits, so at most two pages are held.
      let encoding: Promise<void> | undefined;
      let done = 0;
      for (const [i, page] of pages.entries()) {
        if (job !== latestJob)
          throw new EngineError('cancelled', 'A newer conversion replaced this one.');
        const next = encode(doc.render(page, dpi / 72), format, quality).then((data) => {
          entries[i] = { name: names[i] as string, data };
          progress?.(++done, pages.length);
        });
        // A failure surfaces when this page is awaited; if an earlier page
        // fails first, this one's result is dropped.
        next.catch(() => {});
        await encoding;
        encoding = next;
      }
      await encoding;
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
