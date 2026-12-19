import { parsePageRanges } from '@/platform/page-ranges';

export type Mode = 'keep' | 'delete';

export type Plan = { ok: true; pages: number[] } | { ok: false; error: string };

/**
 * The pages of the new file, as 0-based indices. Keep: in the order typed,
 * repeats allowed. Delete: every other page, in document order.
 */
export function planPages(mode: Mode, ranges: string, pageCount: number): Plan {
  const parsed = parsePageRanges(ranges, pageCount);
  if (!parsed.ok) return parsed;
  const picked = parsed.groups.flat();
  if (mode === 'keep') return { ok: true, pages: picked };
  const removed = new Set(picked);
  const pages = Array.from({ length: pageCount }, (_, i) => i).filter((i) => !removed.has(i));
  if (pages.length === 0)
    return { ok: false, error: 'That removes every page. Leave at least one.' };
  return { ok: true, pages };
}
