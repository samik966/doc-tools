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
import { isAnimated, sniffImage, stripMetadata } from './metadata';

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

/** Holds two decoded copies at a time, briefly: the bitmap and its canvas. */
async function convertOne(file: File, format: ImageFormat, quality?: number): Promise<Blob> {
  return encodeCanvas(toCanvas(await decode(file), format), format, quality);
}

/** The first bytes read for the format and animation. */
const HEAD = 4096;

/**
 * A canvas with the bitmap drawn on it; the bitmap is closed. JPEG has no
 * transparency, so it is drawn over white. Always drawn, not handed over
 * with `bitmaprenderer`: Chromium keeps such a canvas's memory after
 * release (about 100 MB over 60 photos of 12 MP, against 2 MB drawn), and
 * doesn't apply a turned photo's orientation.
 */
function toCanvas(bitmap: ImageBitmap, format: ImageFormat): OffscreenCanvas {
  try {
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
   * Whether the original was kept, with its metadata removed, and why:
   * re-encoding wasn't smaller, it is a PNG that needs no scaling, it is
   * animated, or the browser can't encode its format.
   */
  kept: false | 'compact' | 'lossless' | 'animated' | 'unsupported';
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

/**
 * The bitmap at `width` × `height`: resized by the browser, or by drawing
 * where it rejects or ignores the resize options.
 */
async function scale(full: ImageBitmap, width: number, height: number): Promise<ImageBitmap> {
  try {
    const scaled = await createImageBitmap(full, {
      resizeWidth: width,
      resizeHeight: height,
      resizeQuality: 'high',
    });
    if (scaled.width === width && scaled.height === height) return scaled;
    scaled.close();
  } catch {
    // Drawn below.
  }
  const target = canvas2d(width, height);
  target.context.imageSmoothingQuality = 'high';
  target.context.drawImage(full, 0, 0, width, height);
  return target.canvas.transferToImageBitmap();
}

/** The original without its metadata, if that can be done without decoding. */
async function stripped(
  file: File,
  format: ImageFormat,
  size: { width: number; height: number },
  kept: Exclude<Compressed['kept'], false>,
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
    kept,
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
  // The format left on Keep: an animation stays one, and a PNG stays
  // lossless (drawing on a canvas drops 16-bit channels to 8 and converts
  // its colour profile), unless it has to be scaled.
  // A PNG's acTL can follow a large colour profile or text: then the whole
  // file says.
  const animated =
    same && (isAnimated(head) ?? isAnimated(new Uint8Array(await file.arrayBuffer())) ?? false);
  if (options.format === 'same' && same) {
    const header = sizeFromHeader(new DataView(head.buffer));
    const size = { width: header?.[0] ?? 0, height: header?.[1] ?? 0 };
    if (animated || format === 'png') {
      // Kept without decoding: a damaged file still has to fail here.
      (await decode(file)).close();
    }
    if (animated) {
      // Decoding would keep only the first frame; kept at its size.
      const kept = await stripped(file, format, size, 'animated');
      if (kept) return kept;
      // Never a still frame in place of an animation without saying so.
      throw new EngineError(
        'animated',
        `${file.name} is animated and can't be compressed without losing its animation. To keep its first frame, choose JPEG under More options.`,
      );
    }
    const fits = header && Math.max(...header) <= (options.maxSide ?? Infinity);
    if (format === 'png' && fits) {
      const kept = await stripped(file, format, size, 'lossless');
      if (kept) return kept;
    }
  }
  const full = await decode(file);
  const [width, height] = fitWithin(full.width, full.height, options.maxSide);
  const scaled = width !== full.width || height !== full.height;
  let bitmap = full;
  if (scaled) {
    try {
      bitmap = await scale(full, width, height);
    } finally {
      full.close();
    }
  }
  const canvas = toCanvas(bitmap, format);
  let encoded: Blob | undefined;
  try {
    encoded = await encodeCanvas(canvas, format, format === 'png' ? undefined : options.quality);
  } catch (error) {
    if (!(error instanceof EngineError && error.code === 'unsupported_format')) throw error;
  }
  // A size asked for wins over a smaller file: a scaled image is never
  // swapped for the original.
  // A chosen format makes an animation its first frame, always.
  if (same && !scaled && !animated) {
    const kept = await stripped(
      file,
      format,
      { width, height },
      encoded ? 'compact' : 'unsupported',
    );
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
    let firstError: EngineError | undefined;
    for (const [index, file] of files.entries()) {
      try {
        done.push({ ...(await compressOne(file, options)), index });
      } catch (caught) {
        // One image the browser can't open doesn't cost the others. Every
        // message names its image, for a batch.
        const error = EngineError.from(caught);
        const message = error.message.startsWith(`${file.name} `)
          ? error.message
          : `${file.name}: ${error.message}`;
        firstError ??= new EngineError(error.code, message);
        failed.push({ name: file.name, message });
      }
      progress?.(index + 1, files.length);
    }
    if (firstError && done.length === 0) {
      if (failed.length === 1) throw firstError;
      throw new EngineError(
        firstError.code,
        `None of the images could be compressed. ${failed.map((f) => f.message).join(' ')}`,
      );
    }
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
