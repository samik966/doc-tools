import { formatBytes } from './files';
import { imageSize } from './image-size';

const MB = 1024 * 1024;

/**
 * Measured (ADR 0013): at this size the busiest tools peak at about 1.6 GB
 * of tab memory, which an 8 GB computer has to spare.
 */
export const COMPUTER_LIMIT = 250 * MB;
/** Devices that report 4 GB or less, and touch devices that report nothing. */
export const SMALL_DEVICE_LIMIT = 100 * MB;

/**
 * Memory the workers of a batch may spend at once (ADR 0027): a batch runs
 * on fewer workers, or one as before, where its items need more.
 */
export function batchMemory(): number {
  return smallDevice() ? 320 * MB : 1024 * MB;
}

/** Largest input a tool takes on this device, in bytes: one file, or several together. */
export function inputLimit(): number {
  return smallDevice() ? SMALL_DEVICE_LIMIT : COMPUTER_LIMIT;
}

function smallDevice(): boolean {
  const memory = (navigator as { deviceMemory?: number }).deviceMemory;
  if (memory !== undefined) return memory <= 4;
  return navigator.maxTouchPoints > 0 && matchMedia('(pointer: coarse)').matches;
}

/**
 * Largest picture a tool decodes, in pixels: decoded, each takes 4 bytes,
 * so a small, well-compressed file can still need hundreds of MB.
 */
export function pixelLimit(): number {
  return smallDevice() ? 64_000_000 : 150_000_000;
}

/** Why an image of `width` × `height` is too large to decode here, or `undefined`. */
export function tooManyPixels(
  [width, height]: [number, number],
  limit = pixelLimit(),
): string | undefined {
  if (width * height <= limit) return undefined;
  const mp = (n: number) => `${Math.round(n / 1_000_000)} megapixels`;
  return `This picture is ${width} × ${height} pixels (${mp(width * height)}). Pictures up to ${mp(limit)} work on this device.`;
}

/** Why a picture is too large to decode here, from its header; `undefined` if it fits or its size can't be read. */
export async function pictureProblem(file: File): Promise<string | undefined> {
  const size = await imageSize(file);
  return size && tooManyPixels(size);
}

/** "250 MB". */
export function limitText(limit = inputLimit()): string {
  return `${Math.round(limit / MB)} MB`;
}

/**
 * The `added` files that fit beside `existing` ones, and why the rest don't.
 * `total`: all files together are within the limit (they're processed at
 * once); `each`: every file is (they're processed one at a time).
 */
export function fitting(
  existing: readonly File[],
  added: readonly File[],
  mode: 'each' | 'total',
): { fit: File[]; problem: string | undefined } {
  if (mode === 'total') {
    const problem = tooLarge([...existing, ...added]);
    return { fit: problem ? [] : [...added], problem };
  }
  const big = added.filter((file) => tooLarge([file]));
  const [first] = big;
  const more =
    big.length > 1 ? ` ${big.length - 1} more ${big.length > 2 ? 'are' : 'is'} too large too.` : '';
  return {
    fit: added.filter((file) => !big.includes(file)),
    problem: first && `${tooLarge([first])}${more}`,
  };
}

/** Why `files` are too large for a tool on this device, or `undefined` if they fit. */
export function tooLarge(files: readonly File[], limit = inputLimit()): string | undefined {
  const total = files.reduce((sum, file) => sum + file.size, 0);
  if (total <= limit) return undefined;
  const [only] = files;
  return files.length === 1 && only
    ? `${only.name} is ${formatBytes(total)}. Files up to ${limitText(limit)} work on this device.`
    : `Together these files are ${formatBytes(total)}. Up to ${limitText(limit)} at once works on this device.`;
}
