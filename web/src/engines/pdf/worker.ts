/// <reference lib="webworker" />
/**
 * PDF engine worker: loads the WASM module on first use and runs operations
 * off the main thread. Exposed methods receive transferred ArrayBuffers.
 */
import { concat } from '@/platform/concat';
import { deflate } from '@/platform/deflate';
import { EngineError } from '@/platform/errors';
import { fetchFont } from '@/platform/fonts';
import { imageSamples } from '@/platform/image-samples';
import { loadOnce } from '@/platform/load-once';
import { exposeWorker, type Progress } from '@/platform/worker-rpc';
import { zip } from '@/platform/zip';
import { aesInBrowserFrom, runAes } from './aes';
import { unpack } from './packed';
import { preparePassword } from './password';
import { type PictureSource, pictureToJpeg } from './picture-jpeg';
import init, * as wasm from './pkg/pdf.js';

const load = loadOnce(init);

/** The document with its AES done (ADR 0030); the engine's copy is freed. */
async function finished(pending: wasm.Pending): Promise<Uint8Array> {
  try {
    const places = pending.places();
    const job = {
      // Taken out only when needed.
      key: places.length > 0 ? pending.key() : new Uint8Array(),
      decrypt: pending.decrypt(),
      places,
      ivs: pending.ivs(),
      tails: pending.tails(),
    };
    return await runAes({ ...job, bytes: pending.take() });
  } finally {
    pending.free();
  }
}

/** Image kinds, as `pdf_ops::image_kind`. */
const ENCODED = 0;
const SAMPLES = 1;
const SAMPLES_WITH_ALPHA = 2;

/** Lossy picture compression. */
export interface PictureOptions {
  /** Pixels kept per inch of the size a picture is shown at. */
  ppi: number;
  /** JPEG quality, 0–1. */
  quality: number;
  /**
   * Re-encode only pictures stored larger than `ppi` asks for, leaving one
   * at its shown size as it is, however much a JPEG would save.
   */
  shrinkOnly?: boolean;
  /**
   * Re-encode every colour picture in gray, whatever its size and
   * `shrinkOnly` notwithstanding. Pictures without colour follow the
   * other options.
   */
  gray?: boolean;
}

/** JPEG pictures encoded at once, and the pixels they may hold together. */
const IN_FLIGHT = 2;
const IN_FLIGHT_PIXELS = 50_000_000;
/** A new JPEG must save at least this share of the old picture's bytes. */
const MIN_SAVING = 0.1;

/** `pdf_ops::PictureSource`, in the order `Pictures.list` numbers it. */
/** The engine's picture sources, by number, and whether each may have colour. */
const SOURCES: readonly { kind: PictureSource; colour: boolean }[] = [
  { kind: 'jpeg', colour: true },
  { kind: 'gray', colour: false },
  { kind: 'rgb', colour: true },
  { kind: 'jpeg', colour: false },
];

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
  /** For a template that `needsShaping`: its `pageTexts`, shaped by the shape engine. */
  shaped?: ShapedStamp;
}

/** Text watermark. No size: fit the text to each page. */
export interface WatermarkOptions {
  text: string;
  size?: number;
  /** Above 0, up to 1. */
  opacity: number;
  diagonal: boolean;
  /** For text that `needsShaping`: the text as one line, shaped by the shape engine. */
  shaped?: ShapedStamp;
}

/** A form field with a value of its own, as `form_fields` in `engine/wasm/pdf` lists it. */
export interface FormField {
  /** Fully qualified name: names from the top field down, joined by `.`. */
  name: string;
  kind: 'text' | 'checkbox' | 'radio' | 'choice' | 'button' | 'signature';
  /**
   * Text, the chosen option as shown (one per line in a `multiSelect` list), or a button's on
   * state ('' when off); `signed` for a signature field holding a signature, which a fill breaks.
   */
  value: string;
  /** A choice field's options as shown; a check box's or radio group's on states. */
  options: string[];
  readOnly: boolean;
  multiline: boolean;
  /** A choice field shown as a drop-down rather than a list. */
  combo: boolean;
  /** A list box that takes several options: `value` (and a new value) has one per line. */
  multiSelect: boolean;
  /** Most characters a text field takes; 0 for no limit. */
  maxLen: number;
  /**
   * Where the field shows: 0-based page, `[x, y, width, height]` in points from the top-left of
   * the page as displayed (as marks are placed), and a button's on state.
   */
  widgets: { page: number; box: [number, number, number, number]; on: string | null }[];
}

/** New values by field name; with `lock`, answers become part of the pages and the form goes. */
export interface FillOptions {
  values: Record<string, string>;
  lock: boolean;
  /**
   * For answers in scripts that need shaping: `fillPieces`, shaped, and `fillLines` (given
   * those), shaped; no `lines` when it lists none.
   */
  shaped?: { pieces: Uint8Array; lines?: ShapedStamp };
}

/** Names and values as `fill_form` in engine/wasm/pdf reads them. */
function fillValues(o: FillOptions): string {
  // NUL separates them, so none may hold one (the engine drops them from names).
  return Object.entries(o.values)
    .flat()
    .map((s) => s.replaceAll('\0', ''))
    .join('\0');
}

/** An answer, and the file it was asked of, handed back. */
export interface WithFile<T> {
  result: T;
  file: Uint8Array;
}

/** `\n`-joined lines from the engine as a list: none for an empty string. */
function lineList(joined: string): string[] {
  return joined === '' ? [] : joined.split('\n');
}

/**
 * A mark placed on a page, as `place_marks` in `engine/wasm/pdf` reads it. `rect` is
 * `[x, y, width, height]` in points from the page's displayed top-left corner; `color` is RGB,
 * 0 to 1. Text starts at the rectangle's top-left corner (its size alone matters), lines split at
 * `\n`, laid out as a CSS box in Arial or Liberation Sans at `line-height: normal`.
 */
export type MarkSpec = {
  /** 0-based. */
  page: number;
  rect: [number, number, number, number];
  color: [number, number, number];
} & (
  | { kind: 'text'; text: string; size: number }
  | { kind: 'check' | 'cross' }
  /** A JPEG, PNG or any image the browser decodes: a signature, a stamp. */
  | { kind: 'picture'; image: ArrayBuffer }
);

/** Marks to place. */
export interface MarkOptions {
  marks: MarkSpec[];
  /** For text that `needsShaping`: its `markLines`, shaped by the shape engine. */
  shaped?: ShapedStamp;
}

/** Mark kinds as `place_marks` numbers them. */
const MARK_KINDS = { text: 0, check: 1, cross: 2, picture: 3 } as const;

/** The shape engine's output: lines encoded as in `pdf_font::lines`, and its fonts by name. */
export interface ShapedStamp {
  fonts: string[];
  lines: Uint8Array;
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
  /**
   * With picture options: the pictures looked at (read, and re-encoded or
   * left at their shown size), and how many were replaced, being enough
   * smaller. `grayed`: those replaced that lost their colour, at any size.
   * `unreadable`: those this browser couldn't read or encode.
   * Others (CMYK, masks, …) are never counted. `complete` is false
   * when the pages were too complex to measure, and then none is looked at.
   */
  pictures?: {
    found: number;
    replaced: number;
    grayed: number;
    unreadable: number;
    complete: boolean;
  };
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

/**
 * `compress_prepare` with pictures re-encoded as JPEG by the browser: JPEG
 * pictures two at a time, sample pictures alone. A picture stays as it is
 * unless its JPEG saves enough.
 */
async function withPictures(
  input: Uint8Array,
  options: PictureOptions,
  progress?: Progress,
): Promise<{
  prepared: Uint8Array;
  found: number;
  replaced: number;
  grayed: number;
  unreadable: number;
  complete: boolean;
}> {
  const found = new wasm.Pictures(input, options.ppi);
  const complete = found.complete();
  let looked = 0;
  let unreadable = 0;
  let grayed = 0;
  const results: (Uint8Array | undefined)[] = [];
  const running = new Map<number, Promise<void>>();
  let pixels = 0;
  let sampleRunning = false;
  let done = 0;
  const list = found.list();
  const count = list.length / 6;
  const row = (i: number) =>
    Array.from(list.subarray(i * 6, i * 6 + 6)) as [number, number, number, number, number, number];
  try {
    for (let i = 0; i < count; i++) {
      const [width, height, targetWidth, targetHeight, source, stored] = row(i);
      const known = SOURCES[source];
      // A source this build doesn't know stays as it is.
      if (!known) {
        progress?.(++done, count);
        continue;
      }
      const { kind } = known;
      const toGray = options.gray === true && known.colour;
      const unscaled = targetWidth >= width && targetHeight >= height;
      if (options.shrinkOnly && !toGray && unscaled) {
        looked++;
        progress?.(++done, count);
        continue;
      }
      // Turning gray holds one more RGBA copy.
      const size = width * height * (toGray ? 2 : 1);
      // JPEGs overlap; samples, which are large once inflated, go alone.
      const sample = kind !== 'jpeg';
      while (
        running.size > 0 &&
        (sample || sampleRunning || running.size >= IN_FLIGHT || pixels + size > IN_FLIGHT_PIXELS)
      )
        await Promise.race(running.values());
      let data: Uint8Array | undefined;
      try {
        data = found.data(i);
      } catch {
        // A picture that can't be read stays as it is.
      }
      const job = (async () => {
        try {
          const encoded =
            data &&
            (await pictureToJpeg(
              { data, source: kind, width, height },
              targetWidth,
              targetHeight,
              options.quality,
              toGray,
            ));
          if (!encoded) {
            unreadable++;
            return;
          }
          looked++;
          const { jpeg, decoloured } = encoded;
          // Colour taken out was asked for, whatever its size; the file as a
          // whole is still checked. One that had none follows the other options.
          if (decoloured) {
            results[i] = jpeg;
            grayed++;
          } else if (options.shrinkOnly && unscaled) return;
          else if (jpeg.byteLength <= stored * (1 - MIN_SAVING)) results[i] = jpeg;
        } catch {
          // A picture that can't be encoded stays as it is.
          unreadable++;
        }
      })().finally(() => {
        running.delete(i);
        pixels -= size;
        if (sample) sampleRunning = false;
        progress?.(++done, count);
      });
      pixels += size;
      if (sample) sampleRunning = true;
      running.set(i, job);
    }
    await Promise.all(running.values());
  } catch (error) {
    found.free();
    throw error;
  }
  const chosen: number[] = [];
  const sizes: number[] = [];
  const jpegs: Uint8Array[] = [];
  for (let i = 0; i < count; i++) {
    const jpeg = results[i];
    const [, , targetWidth, targetHeight] = row(i);
    if (jpeg) {
      chosen.push(i);
      sizes.push(targetWidth, targetHeight);
      jpegs.push(jpeg);
    }
  }
  results.length = 0;
  const { data, lengths } = concat(jpegs);
  jpegs.length = 0;
  // Consumes `found`.
  const prepared = found.prepare(Uint32Array.from(chosen), Uint32Array.from(sizes), data, lengths);
  return { prepared, found: looked, replaced: chosen.length, grayed, unreadable, complete };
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

  async compress(
    file: ArrayBuffer,
    pictures?: PictureOptions,
    progress?: Progress,
  ): Promise<CompressResult> {
    await load();
    const input = new Uint8Array(file);
    // The engine rewrites the file and lists what to deflate; the browser's
    // native zlib deflates it; the engine assembles the result.
    const recoded = pictures ? await withPictures(input, pictures, progress) : undefined;
    const prepared = recoded ? recoded.prepared : wasm.compress_prepare(input);
    const [clean, ids, ...parts] = unpack(prepared);
    if (!clean || !ids)
      throw new EngineError('bad_request', 'Something went wrong. Reload the page and try again.');
    const deflated: Uint8Array[] = [];
    for (let i = 0; i < parts.length; i += DEFLATE_BATCH) {
      deflated.push(...(await Promise.all(parts.slice(i, i + DEFLATE_BATCH).map(deflate))));
    }
    const { data, lengths } = concat(deflated);
    deflated.length = 0;
    // Copied: the packed buffer gives no 4-byte alignment.
    const out = wasm.compress_finish(clean, new Uint32Array(ids.slice().buffer), data, lengths);
    const smaller = out.byteLength < input.byteLength;
    const result: CompressResult = {
      data: smaller ? out : input,
      before: input.byteLength,
      smaller,
    };
    if (recoded) {
      const { found, replaced, grayed, unreadable, complete } = recoded;
      result.pictures = { found, replaced, grayed, unreadable, complete };
    }
    return result;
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
    const fonts = await stampFonts(o.template, false, o.shaped);
    return wasm.page_numbers(
      new Uint8Array(file),
      o.template,
      position,
      o.start,
      o.firstPage,
      o.size,
      o.margin,
      fonts.data,
      fonts.lengths,
      o.shaped?.lines,
    );
  },

  async needsShaping(text: string): Promise<boolean> {
    await load();
    return wasm.needs_shaping(text);
  },

  async pageTexts(template: string, start: number, firstPage: number, count: number) {
    await load();
    const texts = wasm.page_texts(template, start, firstPage, count);
    return texts === '' ? [] : texts.split('\n');
  },

  async canEmbedImage(file: ArrayBuffer): Promise<boolean> {
    await load();
    return wasm.can_embed_image(new Uint8Array(file));
  },

  async encryption(file: ArrayBuffer): Promise<Encryption> {
    await load();
    return ENCRYPTION[wasm.encryption(new Uint8Array(file))] ?? 'unsupported';
  },

  async unlock(file: ArrayBuffer, password: string): Promise<Uint8Array> {
    await load();
    const data = new Uint8Array(file);
    const prepared = preparePassword(password);
    const min = aesInBrowserFrom();
    if (prepared === password) return finished(wasm.unlock(data, password, min));
    // Revision 2–4 files take the password as typed (PDFDocEncoding), so try
    // that too. wasm-bindgen copies `data` in, so it can be passed twice.
    let pending: wasm.Pending;
    try {
      pending = wasm.unlock(data, prepared, min);
    } catch (error) {
      if (EngineError.from(error).code !== 'wrong_password') throw error;
      pending = wasm.unlock(data, password, min);
    }
    return finished(pending);
  },

  async protect(file: ArrayBuffer, o: ProtectOptions): Promise<Uint8Array> {
    await load();
    // Bits as `protect` in engine/wasm/pdf/src/lib.rs reads them.
    const allow = (o.allow.print ? 1 : 0) | (o.allow.copy ? 2 : 0) | (o.allow.edit ? 4 : 0);
    const pending = wasm.protect(
      new Uint8Array(file),
      preparePassword(o.password),
      preparePassword(o.ownerPassword),
      allow,
      crypto.getRandomValues(new Uint8Array(32)),
      aesInBrowserFrom(),
    );
    return finished(pending);
  },

  async formFields(file: ArrayBuffer): Promise<FormField[]> {
    await load();
    return JSON.parse(wasm.form_fields(new Uint8Array(file))) as FormField[];
  },

  /** The file comes back with the answer, transferred, as the caller fills it next. */
  async fillPieces(file: ArrayBuffer, o: FillOptions): Promise<WithFile<string[]>> {
    await load();
    const data = new Uint8Array(file);
    return { result: lineList(wasm.fill_pieces(data, fillValues(o), o.lock)), file: data };
  },

  /** The file comes back with the answer, transferred, as the caller fills it next. */
  async fillLines(
    file: ArrayBuffer,
    o: FillOptions,
    pieces: Uint8Array,
  ): Promise<WithFile<string[]>> {
    await load();
    const data = new Uint8Array(file);
    return { result: lineList(wasm.fill_lines(data, fillValues(o), o.lock, pieces)), file: data };
  },

  async fillForm(file: ArrayBuffer, o: FillOptions): Promise<Uint8Array> {
    await load();
    const values = fillValues(o);
    if (o.shaped) {
      const { pieces, lines } = o.shaped;
      const fonts = concat(await Promise.all((lines?.fonts ?? []).map(fetchFont)));
      return wasm.fill_form_shaped(
        new Uint8Array(file),
        values,
        o.lock,
        pieces,
        fonts.data,
        fonts.lengths,
        lines?.lines,
      );
    }
    // wasm-bindgen copies `data` in, so it can be passed twice.
    const data = new Uint8Array(file);
    const font = wasm.fill_font(data, values, o.lock);
    return wasm.fill_form(data, values, o.lock, font ? await fetchFont(font) : undefined);
  },

  /** The lines of text marks' `texts`, in order: what the shape engine shapes for `placeMarks`. */
  async markLines(texts: string[]): Promise<string[]> {
    await load();
    // As `placeMarks` sends them: NUL separates the texts, so none may hold one.
    const joined = texts.map((t) => t.replaceAll('\0', '')).join('\0');
    return texts.length === 0 ? [] : wasm.mark_lines(joined).split('\n');
  },

  async placeMarks(file: ArrayBuffer, o: MarkOptions): Promise<Uint8Array> {
    await load();
    const kinds: number[] = [];
    const pages: number[] = [];
    const numbers: number[] = [];
    // NUL separates the texts, so none may hold one.
    const texts: string[] = [];
    const segments: Uint8Array[] = [];
    const pictureKinds: number[] = [];
    const sizes: number[] = [];
    // Each picture is sent, and embedded, once, however many marks draw it.
    const pictures = new Map<ArrayBuffer, number>();
    for (const [index, mark] of o.marks.entries()) {
      kinds.push(MARK_KINDS[mark.kind]);
      pages.push(mark.page);
      const known = mark.kind === 'picture' ? pictures.get(mark.image) : undefined;
      const picture = mark.kind === 'picture' ? (known ?? pictures.size) : 0;
      numbers.push(...mark.rect, mark.kind === 'text' ? mark.size : picture, ...mark.color);
      if (mark.kind === 'text') texts.push(mark.text.replaceAll('\0', ''));
      if (mark.kind !== 'picture' || known !== undefined) continue;
      pictures.set(mark.image, picture);
      const bytes = new Uint8Array(mark.image);
      if (wasm.can_embed_image(bytes)) {
        segments.push(bytes);
        pictureKinds.push(ENCODED);
        sizes.push(0, 0);
        continue;
      }
      const image = await imageSamples(bytes).catch(() => {
        throw new EngineError(
          'invalid_image',
          `The picture of mark ${index + 1} can't be read. Try saving it as JPEG or PNG.`,
        );
      });
      segments.push(image.rgb);
      if (image.alpha) segments.push(image.alpha);
      pictureKinds.push(image.alpha ? SAMPLES_WITH_ALPHA : SAMPLES);
      sizes.push(image.width, image.height);
    }
    const lines = texts.length === 0 ? '' : wasm.mark_lines(texts.join('\0'));
    const fonts = await stampFonts(lines.replaceAll('\n', ''), false, o.shaped);
    const packed = concat(segments);
    return wasm.place_marks(
      new Uint8Array(file),
      Uint8Array.from(kinds),
      Uint32Array.from(pages),
      Float32Array.from(numbers),
      texts.join('\0'),
      packed.data,
      packed.lengths,
      Uint8Array.from(pictureKinds),
      Uint32Array.from(sizes),
      fonts.data,
      fonts.lengths,
      o.shaped?.lines,
    );
  },

  async watermark(file: ArrayBuffer, o: WatermarkOptions): Promise<Uint8Array> {
    await load();
    const fonts = await stampFonts(o.text, true, o.shaped);
    return wasm.watermark(
      new Uint8Array(file),
      o.text,
      o.size ?? 0,
      o.opacity,
      o.diagonal,
      fonts.data,
      fonts.lengths,
      o.shaped?.lines,
    );
  },
};

export type PdfWorkerApi = typeof api;

/**
 * The fonts a stamp is drawn with, downloaded and packed: those it was
 * shaped with (ADR 0021), or else the one its text needs beyond the
 * standard Helvetica (ADR 0020), if any.
 */
async function stampFonts(text: string, bold: boolean, shaped: ShapedStamp | undefined) {
  const name = wasm.stamp_font(text, bold);
  const names = shaped ? shaped.fonts : name ? [name] : [];
  return concat(await Promise.all(names.map(fetchFont)));
}

exposeWorker(api, { memory: () => load.loaded()?.memory });
