/**
 * Public API of the PDF engine. Features import only this file.
 * The worker and its WASM module load on the first call.
 */

import { EngineError } from '@/platform/errors';
import { createWorkerClient, type Progress } from '@/platform/worker-rpc';
import type {
  CompressResult,
  Encryption,
  OrganizedPage,
  PageLayout,
  PageNumberOptions,
  PdfWorkerApi,
  PictureOptions,
  ProtectOptions,
  SplitResult,
  WatermarkOptions,
} from './worker';

export type {
  CompressResult,
  Encryption,
  OrganizedPage,
  PageLayout,
  PageNumberOptions,
  PictureOptions,
  ProtectOptions,
  SplitResult,
  WatermarkOptions,
};

// Ended after a minute idle: wasm memory never shrinks, and one large file would hold it for the session.
const client = createWorkerClient<PdfWorkerApi>(
  () => new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'pdf-engine' }),
  { idleMs: 60_000 },
);

/**
 * Merge PDFs in the given order. The input buffers are transferred to the
 * worker (they become unusable here), so pass fresh ones, e.g. from `file.arrayBuffer()`.
 */
export function merge(files: ArrayBuffer[]): Promise<Uint8Array> {
  return client.call('merge', [files], files);
}

/** Number of pages. The buffer is transferred. */
export function pageCount(file: ArrayBuffer): Promise<number> {
  return client.call('pageCount', [file], [file]);
}

/**
 * Split one PDF into a file per group of 0-based page indices. One group gives
 * that PDF; several give a ZIP with one entry per group, named by `names`
 * (one name per group). The buffer is transferred.
 */
export function split(
  file: ArrayBuffer,
  groups: number[][],
  names: string[],
): Promise<SplitResult> {
  if (names.length !== groups.length) {
    return Promise.reject(new EngineError('bad_request', 'Each part needs a file name.'));
  }
  return client.call('split', [file, groups, names], [file]);
}

/**
 * Turn page `i` clockwise by `turns[i]` quarter turns; pages past the end of
 * `turns` keep their rotation. The buffer is transferred.
 */
export function rotate(file: ArrayBuffer, turns: number[]): Promise<Uint8Array> {
  return client.call('rotate', [file, turns], [file]);
}

/**
 * A new document with `pages` in that order, each turned as given. Pages not
 * listed are left out. Bookmarks and forms are kept only when every page stays
 * in its order. The buffer is transferred.
 */
export function organize(file: ArrayBuffer, pages: OrganizedPage[]): Promise<Uint8Array> {
  return client.call('organize', [file, pages], [file]);
}

/**
 * One page per image, in order. JPEG and PNG are embedded without
 * re-encoding; other formats the browser can decode are stored losslessly.
 * The buffers are transferred.
 */
export function imagesToPdf(
  files: ArrayBuffer[],
  layout: PageLayout,
  onProgress?: Progress,
): Promise<Uint8Array> {
  return client.call('imagesToPdf', [files, layout], files, onProgress);
}

/** Add page numbers as real text. The buffer is transferred. */
export function pageNumbers(file: ArrayBuffer, options: PageNumberOptions): Promise<Uint8Array> {
  return client.call('pageNumbers', [file, options], [file]);
}

/** Add a semi-transparent text watermark to every page. The buffer is transferred. */
export function watermark(file: ArrayBuffer, options: WatermarkOptions): Promise<Uint8Array> {
  return client.call('watermark', [file, options], [file]);
}

/**
 * Lossless compression: unused objects go, objects are packed into object
 * streams, and uncompressed or poorly encoded streams are deflated. With
 * `pictures`, pictures are also scaled to the size they are shown at and
 * re-encoded as JPEG when that saves bytes; otherwise images and fonts are
 * never re-encoded. The buffer is transferred.
 */
export function compress(
  file: ArrayBuffer,
  pictures?: PictureOptions,
  onProgress?: Progress,
): Promise<CompressResult> {
  return client.call('compress', [file, pictures], [file], onProgress);
}

/**
 * Whether Images to PDF puts this image in as it is, without decoding it
 * (most JPEGs and PNGs). The buffer is transferred.
 */
export function canEmbedImage(file: ArrayBuffer): Promise<boolean> {
  return client.call('canEmbedImage', [file], [file]);
}

/**
 * How a file is protected: `restricted` opens without a password but limits
 * printing, copying or editing. The buffer is transferred.
 */
export function encryption(file: ArrayBuffer): Promise<Encryption> {
  return client.call('encryption', [file], [file]);
}

/**
 * Remove a password and permission limits. `password` is the open or owner
 * password; files with limits only need none. The buffer is transferred.
 */
export function unlock(file: ArrayBuffer, password: string): Promise<Uint8Array> {
  return client.call('unlock', [file, password], [file]);
}

/** Encrypt with AES-256 (PDF 2.0). The buffer is transferred. */
export function protect(file: ArrayBuffer, options: ProtectOptions): Promise<Uint8Array> {
  return client.call('protect', [file, options], [file]);
}
