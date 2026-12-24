import { formatBytes } from '@/platform/files';

/** A kept image's result: with metadata removed, and with none to remove. */
const KEPT = {
  compact: ['already compact, only its hidden data removed', 'Already compact: kept as it was'],
  lossless: ['PNG kept lossless, only its hidden data removed', 'PNG kept lossless, as it was'],
  animated: [
    'animation kept at its size, only its hidden data removed',
    'Animation kept as it was, at its size',
  ],
  unsupported: [
    "this browser can't save its format, so only its hidden data was removed",
    "This browser can't save its format: kept as it was",
  ],
} as const;

/** What compression did to one image, e.g. "2.4 MB to 610 KB, 75% smaller". */
export function describeImage({
  before,
  after,
  kept,
}: {
  before: number;
  after: number;
  kept: false | 'compact' | 'lossless' | 'animated' | 'unsupported';
}): string {
  const sizes = `${formatBytes(before)} to ${formatBytes(after)}`;
  if (kept) {
    const [stripped, same] = KEPT[kept];
    return after < before ? `${sizes}: ${stripped}` : same;
  }
  const change = Math.round((1 - after / before) * 100);
  if (change >= 1) return `${sizes}, ${change}% smaller`;
  if (change <= -1) return `${sizes}, ${-change}% larger`;
  return `${sizes}, about the same`;
}

/**
 * Beside a result's own size: where it came from, e.g. "from 7.1 MB, 73%
 * smaller", after "3 images" when there are several.
 */
export function describeSaving(images: readonly { before: number; after: number }[]): string {
  const before = images.reduce((n, i) => n + i.before, 0);
  const after = images.reduce((n, i) => n + i.after, 0);
  const change = Math.round((1 - after / before) * 100);
  const count = images.length > 1 ? `${images.length} images, ` : '';
  if (change >= 1) return `${count}from ${formatBytes(before)}, ${change}% smaller`;
  if (change <= -1) return `${count}from ${formatBytes(before)}, ${-change}% larger`;
  return `${count}about the same size`;
}
