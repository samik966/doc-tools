/** Page selections typed by people, e.g. "1-3, 5, 8-". Pages are 1-based in text, 0-based in results. */

export type RangeResult = { ok: true; groups: number[][] } | { ok: false; error: string };

/**
 * Parse comma-separated pages and ranges into groups of 0-based indices, one
 * group per item. Forms: `5`, `2-4`, `4-2` (descending), `8-` (to the end), `-3` (from the start).
 */
export function parsePageRanges(text: string, pageCount: number): RangeResult {
  const items = text
    .split(',')
    .map((item) => item.replace(/\s+/g, ''))
    .filter(Boolean);
  if (items.length === 0) return { ok: false, error: 'Enter at least one page or range.' };

  const groups: number[][] = [];
  for (const item of items) {
    const match = /^(\d*)(-?)(\d*)$/.exec(item);
    if (!match || (!match[1] && !match[3]))
      return { ok: false, error: `"${item}" isn't a page or range.` };
    const [, a, dash, b] = match;
    const first = a ? Number(a) : 1;
    const last = dash ? (b ? Number(b) : pageCount) : first;
    for (const page of [first, last]) {
      if (page < 1 || page > pageCount) {
        return {
          ok: false,
          error: `Page ${page} doesn't exist: the file has ${pageCount} page${pageCount === 1 ? '' : 's'}.`,
        };
      }
    }
    const step = last >= first ? 1 : -1;
    const group: number[] = [];
    for (let page = first; page !== last + step; page += step) group.push(page - 1);
    groups.push(group);
  }
  return { ok: true, groups };
}

/** Consecutive groups of `size` pages; the last may be shorter. */
export function chunkPages(pageCount: number, size: number): number[][] {
  const step = Math.max(1, Math.floor(size));
  const groups: number[][] = [];
  for (let start = 0; start < pageCount; start += step) {
    groups.push(Array.from({ length: Math.min(step, pageCount - start) }, (_, i) => start + i));
  }
  return groups;
}

/** "1-3", "5", or "1-2, 4" for display and file names. Expects 0-based indices. */
export function formatPages(pages: number[]): string {
  const parts: string[] = [];
  let i = 0;
  while (i < pages.length) {
    let j = i;
    while (j + 1 < pages.length && pages[j + 1] === (pages[j] as number) + 1) j++;
    const from = (pages[i] as number) + 1;
    const to = (pages[j] as number) + 1;
    parts.push(from === to ? `${from}` : `${from}-${to}`);
    i = j + 1;
  }
  return parts.join(', ');
}
