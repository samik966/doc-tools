import { formatBytes } from './files';

const MB = 1024 * 1024;

/**
 * Largest input a tool takes, in bytes: one file, or several together.
 *
 * Measured (ADR 0013): at this size the busiest tools peak at about 1.6 GB
 * of tab memory, which an 8 GB computer has to spare. Devices that report
 * 4 GB or less, and phones and tablets in browsers that don't report memory,
 * get less.
 */
export function inputLimit(): number {
  return smallDevice() ? 100 * MB : 250 * MB;
}

function smallDevice(): boolean {
  const memory = (navigator as { deviceMemory?: number }).deviceMemory;
  if (memory !== undefined) return memory <= 4;
  return navigator.maxTouchPoints > 0 && matchMedia('(pointer: coarse)').matches;
}

/** "250 MB". */
export function limitText(limit = inputLimit()): string {
  return `${Math.round(limit / MB)} MB`;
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
