/**
 * Public API of the image engine (ADR 0006): the browser's own image codecs,
 * run in a worker. Features import only this file.
 */

import { EngineError } from '@/platform/errors';
import { IMAGE_MIME } from '@/platform/image-encode';
import { imageSize } from '@/platform/image-size';
import { pixelLimit } from '@/platform/limits';
import { outputNames } from '@/platform/names';
import { inPool, poolSize, slotsWithin } from '@/platform/pool';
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
 * Workers for a batch: as many as the largest image's decoding fits in the
 * batch's memory, each holding a decoded bitmap and a canvas of 4 bytes a
 * pixel. An image whose size can't be read counts as the largest allowed.
 */
async function slotsFor(files: File[]): Promise<number> {
  const sizes = await Promise.all(files.map(imageSize));
  const pixels = Math.max(...sizes.map((size) => (size ? size[0] * size[1] : pixelLimit())));
  return Math.min(workers.length, slotsWithin(pixels * 8));
}

const badRequest = () =>
  new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');

/**
 * Convert images to PNG, JPEG or WebP: one image gives that image, several
 * give a ZIP. Stops when `call.signal` aborts, rejecting with code
 * `cancelled`.
 */
export async function convertImages(
  files: File[],
  options: ConvertOptions,
  call: CallOptions = {},
): Promise<ConvertResult> {
  const { format, names, quality } = options;
  if (files.length === 0 || names.length !== files.length) throw badRequest();
  const signal = call.signal;
  const blobs = await inPool(
    files,
    await slotsFor(files),
    (file, _, slot) => worker(slot).call('convertOne', [file, format, quality], [], { signal }),
    call,
  );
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
export async function compressImages(
  files: File[],
  options: CompressOptions,
  call: CallOptions = {},
): Promise<CompressResult> {
  if (files.length === 0) throw badRequest();
  const signal = call.signal;
  const settled = await inPool(
    files,
    await slotsFor(files),
    async (file, _, slot) => {
      try {
        return await worker(slot).call('compressOne', [file, options], [], { signal });
      } catch (caught) {
        const error = EngineError.from(caught);
        // Stopping isn't one image failing.
        if (error.code === 'cancelled' || signal?.aborted) throw error;
        return error;
      }
    },
    call,
  );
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
