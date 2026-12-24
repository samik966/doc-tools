/**
 * Public API of the image engine (ADR 0006): the browser's own image codecs,
 * run in a worker. Features import only this file.
 */

import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
import type {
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

const client = createWorkerClient<ImageWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'image-engine' }),
  // Frees the browser's decoder and canvas memory between uses.
  { idleMs: 60_000 },
);

/**
 * Convert images to PNG, JPEG or WebP: one image gives that image, several
 * give a ZIP. Stops when `call.signal` aborts, rejecting with code
 * `cancelled`.
 */
export function convertImages(
  files: File[],
  options: ConvertOptions,
  call?: CallOptions,
): Promise<ConvertResult> {
  return client.call('convert', [files, options], [], call);
}

/**
 * Make images smaller: scaled, re-encoded and stripped of metadata, each
 * kept as it was (without metadata) where re-encoding isn't smaller. Several
 * also come as a ZIP. Stops when `call.signal` aborts.
 */
export function compressImages(
  files: File[],
  options: CompressOptions,
  call?: CallOptions,
): Promise<CompressResult> {
  return client.call('compress', [files, options], [], call);
}
