/**
 * Public API of the image engine (ADR 0006): the browser's own image codecs,
 * run in a worker. Features import only this file.
 */

import { EngineError } from '@/platform/errors';
import { IMAGE_MIME } from '@/platform/image-encode';
import { imageSize } from '@/platform/image-size';
import { pixelLimit } from '@/platform/limits';
import { outputNames } from '@/platform/names';
import { inPool, poolSize, shortOfMemory, slotsWithin } from '@/platform/pool';
import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
import type {
  Compressed,
  CompressedImage,
  CompressOptions,
  CompressResult,
  ConvertOptions,
  ConvertResult,
  ImageFormat,
  ImageWorkerApi,
} from './worker';

export type {
  CompressedImage,
  CompressOptions,
  CompressResult,
  ConvertOptions,
  ConvertResult,
  ImageFormat,
};

/** Image files' extensions, by format. */
const EXTENSION = { jpeg: 'jpg', png: 'png', webp: 'webp' } as const;

/**
 * Several workers, each encoding one image at a time: a batch goes through
 * them together (ADR 0027). Started on first use; each ends once idle.
 */
const workers = Array.from({ length: poolSize() }, () =>
  createWorkerClient<ImageWorkerApi>(
    () =>
      new Worker(new URL('./worker.ts', import.meta.url), {
        type: 'module',
        name: 'image-engine',
      }),
    // Frees the browser's decoder and canvas memory between uses.
    { idleMs: 60_000 },
  ),
);
const worker = (slot: number) => workers[slot] as (typeof workers)[number];

/**
 * What a worker holds at once for an image, by the job: converting, a
 * decoded bitmap and a canvas (8 bytes a pixel) and the file as read;
 * compressing, also a scaled copy and, for PNG, the pixels in wasm memory
 * with the quantiser's buffers (20 bytes a pixel), and the file twice where
 * it is kept without its metadata (animations, PNGs).
 */
const NEEDS = {
  convert: { pixel: 8, file: 1 },
  compress: { pixel: 20, file: 2 },
} as const;

/**
 * Workers for a batch: as many as the largest image fits in the batch's
 * memory. Headers are read one file at a time; an image whose size can't be
 * read counts as the largest allowed, and fails on its own later.
 */
async function slotsFor(files: File[], job: keyof typeof NEEDS): Promise<number> {
  const need = NEEDS[job];
  let most = 0;
  for (const file of files) {
    const size = await imageSize(file).catch(() => undefined);
    const pixels = size ? size[0] * size[1] : pixelLimit();
    most = Math.max(most, pixels * need.pixel + file.size * need.file);
  }
  return Math.min(workers.length, slotsWithin(most));
}

/**
 * The batch's result, once it is over (succeeded or not) giving back the
 * memory of the workers that asked to: the batch's calls keep them.
 */
async function released<T>(batch: Promise<T>): Promise<T> {
  try {
    return await batch;
  } finally {
    for (const w of workers) w.release();
  }
}

const badRequest = () =>
  new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');

/**
 * Convert images to PNG, JPEG or WebP: one image gives that image, several
 * give a ZIP. Stops when `call.signal` aborts, rejecting with code
 * `cancelled`.
 */
export function convertImages(
  files: File[],
  options: ConvertOptions,
  call: CallOptions = {},
): Promise<ConvertResult> {
  return released(convertBatch(files, options, call));
}

async function convertBatch(
  files: File[],
  options: ConvertOptions,
  call: CallOptions = {},
): Promise<ConvertResult> {
  const { format, names, quality } = options;
  if (files.length === 0 || names.length !== files.length) throw badRequest();
  const signal = call.signal;
  const slots = await slotsFor(files, 'convert');
  const convert = (count: number) =>
    inPool(
      files,
      count,
      (file, _, slot) =>
        worker(slot).call('convertOne', [file, format, quality], [], { signal, keep: true }),
      call,
    );
  let blobs: Blob[];
  try {
    blobs = await convert(slots);
  } catch (error) {
    // A worker short of memory, the estimate being low: again on one, as before the pool.
    if (slots === 1 || !shortOfMemory(error) || signal?.aborted) throw error;
    for (const w of workers) w.release();
    blobs = await convert(1);
  }
  const [only] = blobs;
  if (only && blobs.length === 1) return { data: only, mime: IMAGE_MIME[format] };
  const entries = blobs.map((data, i) => ({ name: names[i] as string, data }));
  return { data: await worker(0).call('zip', [entries], [], { signal }), mime: 'application/zip' };
}

/**
 * Make images smaller: scaled, re-encoded and stripped of metadata, each
 * kept as it was (without metadata) where re-encoding isn't smaller. Several
 * also come as a ZIP. One image that fails doesn't cost the others. Stops
 * when `call.signal` aborts.
 */
export function compressImages(
  files: File[],
  options: CompressOptions,
  call: CallOptions = {},
): Promise<CompressResult> {
  return released(compressBatch(files, options, call));
}

async function compressBatch(
  files: File[],
  options: CompressOptions,
  call: CallOptions = {},
): Promise<CompressResult> {
  if (files.length === 0) throw badRequest();
  const signal = call.signal;
  const one = async (file: File, slot: number) => {
    try {
      return await worker(slot).call('compressOne', [file, options], [], { signal, keep: true });
    } catch (caught) {
      const error = EngineError.from(caught);
      // Stopping isn't one image failing.
      if (error.code === 'cancelled' || signal?.aborted) throw error;
      return error;
    }
  };
  const slots = await slotsFor(files, 'compress');
  const settled = await inPool(files, slots, (file, _, slot) => one(file, slot), call);
  // Images lost to a worker short of memory, the estimate being low: again
  // one at a time, as before the pool.
  if (slots > 1 && settled.some(shortOfMemory)) {
    for (const w of workers) w.release();
    for (const [index, result] of settled.entries()) {
      if (shortOfMemory(result)) settled[index] = await one(files[index] as File, 0);
    }
  }
  return compressResult(files, settled, (entries) =>
    worker(0).call('zip', [entries], [], { signal }),
  );
}

/**
 * Images made smaller, named, with those that failed and why. Every message
 * names its image, for a batch. Each extension follows the format chosen
 * for the image, found in the file on Keep.
 */
export async function compressResult(
  files: File[],
  settled: (Compressed | EngineError)[],
  zip: (entries: { name: string; data: Blob }[]) => Promise<Blob>,
): Promise<CompressResult> {
  const done: (Compressed & { index: number })[] = [];
  const failed: CompressResult['failed'] = [];
  let firstError: EngineError | undefined;
  for (const [index, result] of settled.entries()) {
    const name = files[index]?.name ?? '';
    if (!(result instanceof EngineError)) {
      done.push({ ...result, index });
      continue;
    }
    const message = result.message.startsWith(`${name} `)
      ? result.message
      : `${name}: ${result.message}`;
    firstError ??= new EngineError(result.code, message);
    failed.push({ name, message });
  }
  if (firstError && done.length === 0) {
    if (failed.length === 1) throw firstError;
    throw new EngineError(
      firstError.code,
      `None of the images could be compressed. ${failed.map((f) => f.message).join(' ')}`,
    );
  }
  const names = outputNames(
    done.map((d) => files[d.index]?.name ?? ''),
    done.map((d) => EXTENSION[d.format]),
  );
  const images = done.map(({ format: _, ...d }, i) => ({ ...d, name: names[i] as string }));
  if (images.length === 1) return { images, failed };
  return { images, failed, zip: await zip(images.map(({ name, data }) => ({ name, data }))) };
}
