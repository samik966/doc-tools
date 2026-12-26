/**
 * PNG colour reduction (ADR 0018): the image engine's only WASM, loaded the
 * first time a PNG is compressed. Runs inside the image worker.
 */
import { loadOnce } from '@/platform/load-once';

/** A smaller PNG with a palette, or why there is none. */
export type Reduction =
  | { status: 'palette'; data: Uint8Array; colours: number; exact: boolean }
  /** Only an exact palette was asked for, and the image needs more. */
  | { status: 'not_lossless' }
  /** 256 colours would visibly change the image. */
  | { status: 'too_detailed' }
  /** Animated, turned by Exif, too large here, or damaged: not reduced. */
  | { status: 'skipped' };

/**
 * Most pixels reduced. The engine allows 9 bytes a pixel for what decoding
 * holds at once (fewer pixels for 16-bit images), in wasm memory that never
 * shrinks until the worker closes.
 */
const MAX_PIXELS =
  ((navigator as { deviceMemory?: number }).deviceMemory ?? 4) <= 4 ? 16_000_000 : 40_000_000;

/** Quality from which only an exact palette is made (Light is 85%). */
const LOSSLESS_FROM = 0.85;

/** Set once the module has trapped (out of memory): its state can't be trusted. */
let broken = false;

/** Whether the module trapped: the worker is ended after this call (worker-rpc's `spent`). */
export const spent = () => broken;

const load = loadOnce(async () => {
  const wasm = await import('./pkg/image.js');
  const { memory } = await wasm.default();
  return { wasm, memory };
});

type Wasm = Awaited<ReturnType<typeof load>>['wasm'];
type Result = ReturnType<Wasm['reduce_png']>;

async function run(call: (wasm: Wasm) => Result): Promise<Reduction> {
  if (broken) return { status: 'skipped' };
  let wasm: Wasm;
  try {
    ({ wasm } = await load());
  } catch {
    // Not downloaded (offline before it was ever stored): the PNG is kept or
    // drawn as without reduction, and the download is tried again next time.
    return { status: 'skipped' };
  }
  let result: Result;
  try {
    result = call(wasm);
  } catch (error) {
    // A reported error ("<code>: …") leaves the module usable; anything else
    // (a trap, out of memory) doesn't: the PNG is kept as it was, and the
    // worker ends after this call, the next image getting a fresh module.
    if (!(error instanceof Error && /^[a-z_]+: /.test(error.message))) broken = true;
    return { status: 'skipped' };
  }
  try {
    const status = result.status();
    if (status !== 'palette') return { status: status as 'not_lossless' | 'too_detailed' };
    return { status, data: result.take_png(), colours: result.colours, exact: result.exact };
  } finally {
    result.free();
  }
}

/** Whether `quality` allows colours to be lost. */
const lossy = (quality: number) => (quality < LOSSLESS_FROM ? quality : undefined);

/** Reduce a PNG file's colours; colour profile and pixel size are kept. */
export function reducePng(bytes: Uint8Array, quality: number): Promise<Reduction> {
  return run((wasm) => wasm.reduce_png(bytes, lossy(quality), MAX_PIXELS));
}

/** The wasm module's memory, once loaded. */
export const wasmMemory = () => load.loaded()?.memory;

/** Whether an image of this size may be reduced: check before reading its pixels. */
export const reducible = (width: number, height: number) => width * height <= MAX_PIXELS;

/**
 * Reduce pixels read from a canvas (straight alpha), with the body of the
 * iCCP chunk for their colours when they aren't sRGB.
 */
export function reducePixels(
  image: ImageData,
  quality: number,
  iccp?: Uint8Array,
): Promise<Reduction> {
  if (!reducible(image.width, image.height)) return Promise.resolve({ status: 'skipped' });
  return run((wasm) =>
    wasm.reduce_rgba(
      new Uint8Array(image.data.buffer, image.data.byteOffset, image.data.byteLength),
      image.width,
      image.height,
      lossy(quality),
      iccp,
    ),
  );
}
