/// <reference lib="webworker" />
/**
 * Image engine worker: decodes with the browser's own decoders
 * (`createImageBitmap`) and encodes with its encoders. No WASM. See ADR 0006.
 */
import { EngineError } from '@/platform/errors';
import { canvas2d, encodeCanvas, IMAGE_MIME, type ImageFormat } from '@/platform/image-encode';
import { exposeWorker, type Progress } from '@/platform/worker-rpc';
import { zipBlobs } from '@/platform/zip';

export type { ImageFormat };

export interface ConvertOptions {
  format: ImageFormat;
  /** One output file name per input, in the same order. */
  names: string[];
  /** 0–1, for JPEG and WebP. */
  quality?: number;
}

export interface ConvertResult {
  /** The image, or a ZIP of several. */
  data: Blob;
  mime: string;
}

/** Decode one image, EXIF orientation applied and colours converted to sRGB. */
async function decode(file: File): Promise<ImageBitmap> {
  try {
    return await createImageBitmap(file);
  } catch {
    throw new EngineError(
      'unreadable_image',
      `${file.name} can't be opened. It may be damaged, or in a format this browser can't read.`,
    );
  }
}

/** A canvas that takes over the bitmap's pixels without copying them. */
function bitmapCanvas(bitmap: ImageBitmap): OffscreenCanvas {
  try {
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    const context = canvas.getContext('bitmaprenderer');
    if (context) {
      context.transferFromImageBitmap(bitmap);
      return canvas;
    }
  } catch {
    // Too large: reported below.
  }
  throw new EngineError('too_large', 'The image is too large for this browser.');
}

/**
 * Holds one decoded copy at a time: PNG and WebP hand the bitmap to the canvas
 * without a copy; JPEG draws it over white (no alpha) and closes it before encoding.
 */
async function convertOne(file: File, format: ImageFormat, quality?: number): Promise<Blob> {
  const bitmap = await decode(file);
  let canvas: OffscreenCanvas;
  try {
    if (format === 'jpeg') {
      const target = canvas2d(bitmap.width, bitmap.height);
      target.context.fillStyle = '#fff';
      target.context.fillRect(0, 0, bitmap.width, bitmap.height);
      target.context.drawImage(bitmap, 0, 0);
      canvas = target.canvas;
    } else {
      canvas = bitmapCanvas(bitmap);
    }
  } finally {
    bitmap.close();
  }
  return encodeCanvas(canvas, format, quality);
}

/** Each convert call takes a number; an older call stops at its next image. */
let latestJob = 0;

const api = {
  /** Re-encode images one at a time. Files arrive by reference, not copied. */
  async convert(
    files: File[],
    options: ConvertOptions,
    progress?: Progress,
  ): Promise<ConvertResult> {
    const { format, names, quality } = options;
    if (files.length === 0 || names.length !== files.length) {
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    }
    const job = ++latestJob;
    const entries = [];
    for (const [i, file] of files.entries()) {
      if (job !== latestJob)
        throw new EngineError('cancelled', 'A newer conversion replaced this one.');
      entries.push({ name: names[i] as string, data: await convertOne(file, format, quality) });
      progress?.(i + 1, files.length);
    }
    const [only] = entries;
    return only && entries.length === 1
      ? { data: only.data, mime: IMAGE_MIME[format] }
      : { data: await zipBlobs(entries), mime: 'application/zip' };
  },
};

export type ImageWorkerApi = typeof api;
exposeWorker(api);
