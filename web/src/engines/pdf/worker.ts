/// <reference lib="webworker" />
/**
 * PDF engine worker: loads the WASM module on first use and runs operations
 * off the main thread. Exposed methods receive transferred ArrayBuffers.
 */
import { deflate } from '@/platform/deflate';
import { EngineError } from '@/platform/errors';
import { imageSamples } from '@/platform/image-samples';
import { exposeWorker, type Progress } from '@/platform/worker-rpc';
import { zip } from '@/platform/zip';
import { unpack } from './packed';
import { preparePassword } from './password';
import init, * as wasm from './pkg/pdf.js';

let ready: Promise<unknown> | undefined;
const load = () => (ready ??= init());

/** Join buffers into one (one copy, inside the worker) for a single hand-off to WASM. */
function concat(parts: (ArrayBuffer | Uint8Array)[]): { data: Uint8Array; lengths: Uint32Array } {
  const lengths = Uint32Array.from(parts, (p) => p.byteLength);
  const data = new Uint8Array(lengths.reduce((sum, n) => sum + n, 0));
  let offset = 0;
  for (const part of parts) {
    data.set(part instanceof Uint8Array ? part : new Uint8Array(part), offset);
    offset += part.byteLength;
  }
  return { data, lengths };
}

/** Image kinds, as `pdf_ops::image_kind`. */
const ENCODED = 0;
const SAMPLES = 1;
const SAMPLES_WITH_ALPHA = 2;

/** Page number positions, in the order of `pdf_ops::Position::ALL`. */
const POSITIONS = [
  'top-left',
  'top-center',
  'top-right',
  'bottom-left',
  'bottom-center',
  'bottom-right',
] as const;

/** Page numbering. Sizes in points. */
export interface PageNumberOptions {
  /** `{n}` becomes the page's number, `{total}` the last number. */
  template: string;
  position: (typeof POSITIONS)[number];
  /** Number of the first numbered page. */
  start: number;
  /** 0-based index of the first page to number. */
  firstPage: number;
  size: number;
  margin: number;
}

/** Text watermark. No size: fit the text to each page. */
export interface WatermarkOptions {
  text: string;
  size?: number;
  /** Above 0, up to 1. */
  opacity: number;
  diagonal: boolean;
}

/** One page of an organized document. */
export interface OrganizedPage {
  /** 0-based index in the source. */
  index: number;
  /** Extra clockwise quarter turns, 0–3. */
  turns: number;
}

/** Page size for images → PDF, in points. No paper: each page fits its image. */
export interface PageLayout {
  paper?: readonly [width: number, height: number];
  margin: number;
}

/** Result of lossless compression. */
export interface CompressResult {
  data: Uint8Array;
  /** Size of the input, in bytes. */
  before: number;
  /** `false` when the rewrite wasn't smaller: `data` is then the input. */
  smaller: boolean;
}

/** Deflate jobs in flight at once: enough to overlap, few enough to cap memory. */
const DEFLATE_BATCH = 16;

/** How a file is protected, indexed by the code `wasm.encryption` returns. */
const ENCRYPTION = ['none', 'restricted', 'password', 'unsupported'] as const;
export type Encryption = (typeof ENCRYPTION)[number];

/**
 * Encryption settings. Without an owner password the user password also
 * lifts the limits; with neither, the limits are advisory only.
 */
export interface ProtectOptions {
  /** Needed to open the file. Empty: it opens without one. */
  password: string;
  /** Lifts the limits below. Empty: same as `password`. */
  ownerPassword: string;
  allow: { print: boolean; copy: boolean; edit: boolean };
}

/** A split result: the only PDF, or a ZIP of all of them. */
export interface SplitResult {
  data: Uint8Array;
  zipped: boolean;
}

const api = {
  async merge(files: ArrayBuffer[]): Promise<Uint8Array> {
    await load();
    const { data, lengths } = concat(files);
    return wasm.merge(data, lengths);
  },

  async pageCount(file: ArrayBuffer): Promise<number> {
    await load();
    return wasm.page_count(new Uint8Array(file));
  },

  async split(file: ArrayBuffer, groups: number[][], names: string[]): Promise<SplitResult> {
    await load();
    const pdfs = unpack(
      wasm.split(
        new Uint8Array(file),
        Uint32Array.from(groups.flat()),
        Uint32Array.from(groups, (g) => g.length),
      ),
    );
    const [only] = pdfs;
    if (pdfs.length === 1 && only) return { data: only, zipped: false };
    return { data: zip(pdfs.map((data, i) => ({ name: names[i] as string, data }))), zipped: true };
  },

  async imagesToPdf(
    files: ArrayBuffer[],
    layout: PageLayout,
    progress?: Progress,
  ): Promise<Uint8Array> {
    await load();
    const segments: Uint8Array[] = [];
    const kinds: number[] = [];
    const sizes: number[] = [];
    for (const [index, file] of files.entries()) {
      const bytes = new Uint8Array(file);
      if (wasm.can_embed_image(bytes)) {
        segments.push(bytes);
        kinds.push(ENCODED);
        sizes.push(0, 0);
        progress?.(index + 1, files.length);
        continue;
      }
      const image = await imageSamples(bytes).catch(() => {
        throw new EngineError(
          'invalid_image',
          `Image ${index + 1} can't be read. Try saving it as JPEG or PNG.`,
        );
      });
      segments.push(image.rgb);
      if (image.alpha) segments.push(image.alpha);
      kinds.push(image.alpha ? SAMPLES_WITH_ALPHA : SAMPLES);
      sizes.push(image.width, image.height);
      progress?.(index + 1, files.length);
    }
    const { data, lengths } = concat(segments);
    return wasm.images_to_pdf(
      data,
      lengths,
      Uint8Array.from(kinds),
      Uint32Array.from(sizes),
      Float32Array.from([layout.paper?.[0] ?? 0, layout.paper?.[1] ?? 0, layout.margin]),
    );
  },

  async compress(file: ArrayBuffer): Promise<CompressResult> {
    await load();
    const input = new Uint8Array(file);
    // The engine rewrites the file and lists what to deflate; the browser's
    // native zlib deflates it; the engine assembles the result.
    const [clean, recoded, ...parts] = unpack(wasm.compress_prepare(input));
    if (!clean || !recoded)
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    const deflated: Uint8Array[] = [];
    for (let i = 0; i < parts.length; i += DEFLATE_BATCH) {
      deflated.push(...(await Promise.all(parts.slice(i, i + DEFLATE_BATCH).map(deflate))));
    }
    const { data, lengths } = concat(deflated);
    deflated.length = 0;
    // Copied: the packed buffer gives no 4-byte alignment.
    const ids = new Uint32Array(recoded.slice().buffer);
    const out = wasm.compress_finish(clean, ids, data, lengths);
    const smaller = out.byteLength < input.byteLength;
    return { data: smaller ? out : input, before: input.byteLength, smaller };
  },

  async rotate(file: ArrayBuffer, turns: number[]): Promise<Uint8Array> {
    await load();
    return wasm.rotate(new Uint8Array(file), Uint8Array.from(turns));
  },

  async organize(file: ArrayBuffer, pages: OrganizedPage[]): Promise<Uint8Array> {
    await load();
    return wasm.organize(
      new Uint8Array(file),
      Uint32Array.from(pages, (p) => p.index),
      Uint8Array.from(pages, (p) => p.turns),
    );
  },

  async pageNumbers(file: ArrayBuffer, o: PageNumberOptions): Promise<Uint8Array> {
    await load();
    const position = POSITIONS.indexOf(o.position);
    return wasm.page_numbers(
      new Uint8Array(file),
      o.template,
      position,
      o.start,
      o.firstPage,
      o.size,
      o.margin,
    );
  },

  async encryption(file: ArrayBuffer): Promise<Encryption> {
    await load();
    return ENCRYPTION[wasm.encryption(new Uint8Array(file))] ?? 'unsupported';
  },

  async unlock(file: ArrayBuffer, password: string): Promise<Uint8Array> {
    await load();
    const data = new Uint8Array(file);
    const prepared = preparePassword(password);
    if (prepared === password) return wasm.unlock(data, password);
    // Revision 2–4 files take the password as typed (PDFDocEncoding), so try
    // that too. wasm-bindgen copies `data` in, so it can be passed twice.
    try {
      return wasm.unlock(data, prepared);
    } catch (error) {
      if (EngineError.from(error).code !== 'wrong_password') throw error;
      return wasm.unlock(data, password);
    }
  },

  async protect(file: ArrayBuffer, o: ProtectOptions): Promise<Uint8Array> {
    await load();
    // Bits as `protect` in engine/wasm/pdf/src/lib.rs reads them.
    const allow = (o.allow.print ? 1 : 0) | (o.allow.copy ? 2 : 0) | (o.allow.edit ? 4 : 0);
    return wasm.protect(
      new Uint8Array(file),
      preparePassword(o.password),
      preparePassword(o.ownerPassword),
      allow,
      crypto.getRandomValues(new Uint8Array(32)),
    );
  },

  async watermark(file: ArrayBuffer, o: WatermarkOptions): Promise<Uint8Array> {
    await load();
    return wasm.watermark(new Uint8Array(file), o.text, o.size ?? 0, o.opacity, o.diagonal);
  },
};

export type PdfWorkerApi = typeof api;
exposeWorker(api);
