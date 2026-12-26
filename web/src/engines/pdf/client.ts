/**
 * Public API of the PDF engine. Features import only this file.
 * The worker and its WASM module load on the first call.
 */

import { EngineError } from '@/platform/errors';
import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
import type {
  CompressResult,
  Encryption,
  FillOptions,
  FormField,
  MarkOptions,
  MarkSpec,
  OrganizedPage,
  PageLayout,
  PageNumberOptions,
  PdfWorkerApi,
  PictureOptions,
  ProtectOptions,
  ShapedStamp,
  SplitResult,
  WatermarkOptions,
  WithFile,
} from './worker';

export type {
  CompressResult,
  Encryption,
  FillOptions,
  FormField,
  MarkOptions,
  MarkSpec,
  OrganizedPage,
  PageLayout,
  PageNumberOptions,
  PictureOptions,
  ProtectOptions,
  ShapedStamp,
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
export function merge(files: ArrayBuffer[], call?: CallOptions): Promise<Uint8Array> {
  return client.call('merge', [files], files, call);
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
  call?: CallOptions,
): Promise<SplitResult> {
  if (names.length !== groups.length) {
    return Promise.reject(new EngineError('bad_request', 'Each part needs a file name.'));
  }
  return client.call('split', [file, groups, names], [file], call);
}

/**
 * Turn page `i` clockwise by `turns[i]` quarter turns; pages past the end of
 * `turns` keep their rotation. The buffer is transferred.
 */
export function rotate(
  file: ArrayBuffer,
  turns: number[],
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('rotate', [file, turns], [file], call);
}

/**
 * A new document with `pages` in that order, each turned as given. Pages not
 * listed are left out. Bookmarks and forms are kept only when every page stays
 * in its order. The buffer is transferred.
 */
export function organize(
  file: ArrayBuffer,
  pages: OrganizedPage[],
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('organize', [file, pages], [file], call);
}

/**
 * One page per image, in order. JPEG and PNG are embedded without
 * re-encoding; other formats the browser can decode are stored losslessly.
 * The buffers are transferred.
 */
export function imagesToPdf(
  files: ArrayBuffer[],
  layout: PageLayout,
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('imagesToPdf', [files, layout], files, call);
}

/** Add page numbers as real text. The buffer is transferred. */
export function pageNumbers(
  file: ArrayBuffer,
  options: PageNumberOptions,
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('pageNumbers', [file, options], [file], call);
}

/**
 * Whether stamp text is in a script that needs the shape engine (Indic,
 * Thai, Arabic, Hebrew and others): then pass it, shaped, as `shaped`.
 */
export function needsShaping(text: string): Promise<boolean> {
  return client.call('needsShaping', [text]);
}

/** The text of each numbered page, from `firstPage` (0-based) to the last of `count`. */
export function pageTexts(
  template: string,
  start: number,
  firstPage: number,
  count: number,
): Promise<string[]> {
  return client.call('pageTexts', [template, start, firstPage, count]);
}

/** The form fields of a PDF; empty when it has no form. The buffer is transferred. */
export function formFields(file: ArrayBuffer, call?: CallOptions): Promise<FormField[]> {
  return client.call('formFields', [file], [file], call);
}

/**
 * For answers in scripts that need shaping (ADR 0031): the texts the shape engine measures, one
 * line each; none when `fillForm` draws the answers itself. The buffer is transferred, and
 * comes back as `file`.
 */
export function fillPieces(
  file: ArrayBuffer,
  options: FillOptions,
  call?: CallOptions,
): Promise<WithFile<string[]>> {
  return client.call('fillPieces', [file, options], [file], call);
}

/**
 * The lines filling draws, laid out with `pieces` (`fillPieces`, shaped): what the shape engine
 * shapes for `fillForm`'s `shaped.lines`. The buffer is transferred, and comes back as `file`.
 */
export function fillLines(
  file: ArrayBuffer,
  options: FillOptions,
  pieces: Uint8Array,
  call?: CallOptions,
): Promise<WithFile<string[]>> {
  return client.call('fillLines', [file, options, pieces], [file], call);
}

/**
 * Fill form fields by name. With `lock`, the answers are drawn into the pages
 * and the form is removed, so they can't be changed. The buffer is transferred.
 */
export function fillForm(
  file: ArrayBuffer,
  options: FillOptions,
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('fillForm', [file, options], [file], call);
}

/** The lines of text marks' `texts`, in order: what the shape engine shapes for `placeMarks`. */
export function markLines(texts: string[]): Promise<string[]> {
  return client.call('markLines', [texts]);
}

/**
 * Place text, ticks, crosses and pictures (a signature) on pages, as part of the pages. The
 * buffers, the file's and the pictures', are transferred.
 */
export function placeMarks(
  file: ArrayBuffer,
  options: MarkOptions,
  call?: CallOptions,
): Promise<Uint8Array> {
  const pictures = options.marks.flatMap((m) => (m.kind === 'picture' ? [m.image] : []));
  // One picture can serve several marks (a signature on every page): each buffer once.
  return client.call('placeMarks', [file, options], [...new Set([file, ...pictures])], call);
}

/** Add a semi-transparent text watermark to every page. The buffer is transferred. */
export function watermark(
  file: ArrayBuffer,
  options: WatermarkOptions,
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('watermark', [file, options], [file], call);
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
  call?: CallOptions,
): Promise<CompressResult> {
  return client.call('compress', [file, pictures], [file], call);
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
export function unlock(
  file: ArrayBuffer,
  password: string,
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('unlock', [file, password], [file], call);
}

/** Encrypt with AES-256 (PDF 2.0). The buffer is transferred. */
export function protect(
  file: ArrayBuffer,
  options: ProtectOptions,
  call?: CallOptions,
): Promise<Uint8Array> {
  return client.call('protect', [file, options], [file], call);
}
