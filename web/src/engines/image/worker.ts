/// <reference lib="webworker" />
/**
 * Image engine worker: decodes with the browser's own decoders
 * (`createImageBitmap`) and encodes with its encoders. No WASM. See ADR 0006.
 */
import { EngineError } from '@/platform/errors';
import { canvas2d, encodeCanvas, IMAGE_MIME, type ImageFormat } from '@/platform/image-encode';
import { sniffImage, stripMetadata } from '@/platform/image-metadata';
import { outputNames } from '@/platform/names';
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

export interface CompressOptions {
  /** 'same' keeps JPEG, PNG and WebP as they are; other formats become JPEG. */
  format: ImageFormat | 'same';
  /** 0–1, for JPEG and WebP. */
  quality: number;
  /** Longest side in pixels; larger images are scaled down to it. */
  maxSide?: number;
}

export interface CompressedImage {
  name: string;
  data: Blob;
  mime: string;
  /** Bytes before and after. */
  before: number;
  after: number;
  width: number;
  height: number;
  /** Re-encoding wasn't smaller: the original, with its metadata removed. */
  kept: boolean;
}

export interface CompressResult {
  images: CompressedImage[];
  /** All of them in a ZIP, when there are several. */
  zip?: Blob;
}

const EXTENSION = { jpeg: 'jpg', png: 'png', webp: 'webp' } as const;

/** Width and height scaled so the longer side is at most `max`. */
export function fitWithin(width: number, height: number, max = Infinity): [number, number] {
  const scale = Math.min(1, max / Math.max(width, height));
  return [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))];
}

/** Re-encode one image, or keep it, without metadata, where that is smaller. */
async function compressOne(
  file: File,
  options: CompressOptions,
): Promise<Omit<CompressedImage, 'name'> & { format: ImageFormat }> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const source = sniffImage(bytes);
  const format = options.format === 'same' ? (source ?? 'jpeg') : options.format;
  const full = await decode(file);
  const [width, height] = fitWithin(full.width, full.height, options.maxSide);
  const scaled = width !== full.width || height !== full.height;
  let bitmap = full;
  if (scaled) {
    try {
      bitmap = await createImageBitmap(full, {
        resizeWidth: width,
        resizeHeight: height,
        resizeQuality: 'high',
      });
    } finally {
      full.close();
    }
  }
  let canvas: OffscreenCanvas;
  try {
    if (format === 'jpeg') {
      const target = canvas2d(width, height);
      target.context.fillStyle = '#fff';
      target.context.fillRect(0, 0, width, height);
      target.context.drawImage(bitmap, 0, 0);
      canvas = target.canvas;
    } else {
      canvas = bitmapCanvas(bitmap);
    }
  } finally {
    bitmap.close();
  }
  const encoded = await encodeCanvas(
    canvas,
    format,
    format === 'png' ? undefined : options.quality,
  );
  // Same format and size: the original, without its metadata, if that is smaller.
  if (format === source && !scaled) {
    const stripped = stripMetadata(bytes);
    if (stripped && stripped.byteLength <= encoded.size) {
      return {
        data: new Blob([stripped as Uint8Array<ArrayBuffer>], { type: IMAGE_MIME[format] }),
        mime: IMAGE_MIME[format],
        format,
        before: file.size,
        after: stripped.byteLength,
        width,
        height,
        kept: true,
      };
    }
  }
  return {
    data: encoded,
    mime: IMAGE_MIME[format],
    format,
    before: file.size,
    after: encoded.size,
    width,
    height,
    kept: false,
  };
}

const api = {
  /**
   * Make images smaller one at a time: scaled to `maxSide`, re-encoded, and
   * stripped of metadata. Several are also given as a ZIP.
   */
  async compress(
    files: File[],
    options: CompressOptions,
    progress?: Progress,
  ): Promise<CompressResult> {
    if (files.length === 0) {
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    }
    const done: Awaited<ReturnType<typeof compressOne>>[] = [];
    for (const [i, file] of files.entries()) {
      done.push(await compressOne(file, options));
      progress?.(i + 1, files.length);
    }
    const names = outputNames(
      files.map((f) => f.name),
      done.map((d) => EXTENSION[d.format]),
    );
    const images = done.map(({ format: _, ...d }, i) => ({ ...d, name: names[i] as string }));
    if (images.length === 1) return { images };
    return { images, zip: await zipBlobs(images.map(({ name, data }) => ({ name, data }))) };
  },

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
    const entries = [];
    for (const [i, file] of files.entries()) {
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
