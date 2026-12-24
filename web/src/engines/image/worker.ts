/// <reference lib="webworker" />
/**
 * Image engine worker: decodes with the browser's own decoders
 * (`createImageBitmap`) and encodes with its encoders. No WASM. See ADR 0006.
 */
import { EngineError } from '@/platform/errors';
import { canvas2d, encodeCanvas, IMAGE_MIME, type ImageFormat } from '@/platform/image-encode';
import { sizeFromHeader } from '@/platform/image-size';
import { outputNames } from '@/platform/names';
import { exposeWorker, type Progress } from '@/platform/worker-rpc';
import { zipBlobs } from '@/platform/zip';
import { isAnimated, mayBeTurned, sniffImage, stripMetadata } from './metadata';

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

/** Holds one decoded copy at a time, or two for JPEG or a turned image (see toCanvas). */
async function convertOne(file: File, format: ImageFormat, quality?: number): Promise<Blob> {
  const head = new Uint8Array(await file.slice(0, HEAD).arrayBuffer());
  const canvas = toCanvas(await decode(file), format, mayBeTurned(head));
  return encodeCanvas(canvas, format, quality);
}

/** The first bytes read for the format, orientation and animation. */
const HEAD = 4096;

/**
 * A canvas holding the bitmap, which is closed. JPEG has no transparency, so
 * it is drawn over white. Otherwise the pixels are handed over without a
 * copy, unless the image may be turned: Chromium keeps a turned image's
 * pixels as stored, and only drawing applies the turn.
 */
function toCanvas(bitmap: ImageBitmap, format: ImageFormat, turned: boolean): OffscreenCanvas {
  try {
    if (format !== 'jpeg' && !turned) return bitmapCanvas(bitmap);
    const { width, height } = bitmap;
    const target = canvas2d(width, height);
    if (format === 'jpeg') {
      target.context.fillStyle = '#fff';
      target.context.fillRect(0, 0, width, height);
    }
    target.context.drawImage(bitmap, 0, 0);
    return target.canvas;
  } finally {
    bitmap.close();
  }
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
  /** Its place among the files given. */
  index: number;
  data: Blob;
  mime: string;
  /** Bytes before and after. */
  before: number;
  after: number;
  width: number;
  height: number;
  /**
   * The original, with its metadata removed: re-encoding wasn't smaller, it
   * is animated, or the browser can't encode its format.
   */
  kept: boolean;
}

export interface CompressResult {
  images: CompressedImage[];
  /** Images that couldn't be compressed, with the reason. */
  failed: { name: string; message: string }[];
  /** All of them in a ZIP, when there are several. */
  zip?: Blob;
}

const EXTENSION = { jpeg: 'jpg', png: 'png', webp: 'webp' } as const;
const LABEL = { jpeg: 'JPEG', png: 'PNG', webp: 'WebP' } as const;

/** Width and height scaled so the longer side is at most `max`. */
function fitWithin(width: number, height: number, max = Infinity): [number, number] {
  const scale = Math.min(1, max / Math.max(width, height));
  return [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))];
}

type Compressed = Omit<CompressedImage, 'name' | 'index'> & { format: ImageFormat };

/** The original without its metadata, if that can be done without decoding. */
async function stripped(
  file: File,
  format: ImageFormat,
  size: { width: number; height: number },
): Promise<Compressed | undefined> {
  const bytes = stripMetadata(new Uint8Array(await file.arrayBuffer()));
  if (!bytes) return undefined;
  const mime = IMAGE_MIME[format];
  return {
    data: new Blob([bytes as Uint8Array<ArrayBuffer>], { type: mime }),
    mime,
    format,
    before: file.size,
    after: bytes.byteLength,
    ...size,
    kept: true,
  };
}

/**
 * Re-encode one image; in its own format, keep the original without its
 * metadata instead where that is smaller (never larger than it was), where
 * it is animated, or where the browser can't encode the format.
 */
async function compressOne(file: File, options: CompressOptions): Promise<Compressed> {
  // The first bytes say the format; the whole file is read only to keep it.
  const head = new Uint8Array(await file.slice(0, HEAD).arrayBuffer());
  const source = sniffImage(head);
  const format = options.format === 'same' ? (source ?? 'jpeg') : options.format;
  const same = format === source;
  // A PNG's acTL can follow a large colour profile or text: then the whole
  // file says.
  const animated =
    isAnimated(head) ?? (same && isAnimated(new Uint8Array(await file.arrayBuffer())));
  if (same && animated) {
    // Decoding would keep only the first frame.
    const size = sizeFromHeader(new DataView(head.buffer));
    const kept = size && (await stripped(file, format, { width: size[0], height: size[1] }));
    if (kept) return kept;
    // Never a still frame in place of an animation without saying so.
    throw new EngineError(
      'animated',
      `${file.name} is animated and can't be compressed without losing its animation. To keep its first frame, choose JPEG under More options.`,
    );
  }
  const full = await decode(file);
  const original = { width: full.width, height: full.height };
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
      // A browser that ignores the resize options: scale by drawing.
      if (bitmap.width !== width || bitmap.height !== height) {
        bitmap.close();
        const target = canvas2d(width, height);
        target.context.imageSmoothingQuality = 'high';
        target.context.drawImage(full, 0, 0, width, height);
        bitmap = target.canvas.transferToImageBitmap();
      }
    } finally {
      full.close();
    }
  }
  // A JPEG has no transparency: when it isn't turned, its pixels need no
  // white backing and are handed over without a copy.
  const opaque = source === 'jpeg' && format === 'jpeg';
  const canvas = toCanvas(bitmap, opaque ? 'png' : format, mayBeTurned(head));
  let encoded: Blob | undefined;
  try {
    encoded = await encodeCanvas(canvas, format, format === 'png' ? undefined : options.quality);
  } catch (error) {
    if (!(error instanceof EngineError && error.code === 'unsupported_format')) throw error;
  }
  if (same && (!encoded || encoded.size >= file.size || !scaled)) {
    const kept = await stripped(file, format, original);
    if (kept && (!encoded || kept.after <= encoded.size)) return kept;
  }
  if (!encoded) {
    throw new EngineError(
      'unsupported_format',
      `This browser can't save ${LABEL[format]} images. Choose JPEG under More options.`,
    );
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
    const done: (Compressed & { index: number })[] = [];
    const failed: CompressResult['failed'] = [];
    let firstError: unknown;
    for (const [index, file] of files.entries()) {
      try {
        done.push({ ...(await compressOne(file, options)), index });
      } catch (error) {
        // One image the browser can't open doesn't cost the others.
        firstError ??= error;
        const message = error instanceof EngineError ? error.message : "It couldn't be compressed.";
        failed.push({
          name: file.name,
          // Every message names its image, for a batch.
          message: message.includes(file.name) ? message : `${file.name}: ${message}`,
        });
      }
      progress?.(index + 1, files.length);
    }
    if (done.length === 0) throw firstError;
    // Named here, not by the caller as in `convert`: each extension follows
    // the format found in the file.
    const names = outputNames(
      done.map((d) => files[d.index]?.name ?? ''),
      done.map((d) => EXTENSION[d.format]),
    );
    const images = done.map(({ format: _, ...d }, i) => ({ ...d, name: names[i] as string }));
    if (images.length === 1) return { images, failed };
    return {
      images,
      failed,
      zip: await zipBlobs(images.map(({ name, data }) => ({ name, data }))),
    };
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
