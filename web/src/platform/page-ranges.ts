/** Page selections typed by people, e.g. "1-3, 5, 8-". Pages are 1-based in text, 0-based in results. */

export type RangeResult = { ok: true; groups: number[][] } | { ok: false; error: string };

/**
 * Parse comma-separated pages and ranges into groups of 0-based indices, one
 * group per item. Forms: `5`, `2-4`, `4-2` (descending), `8-` (to the end), `-3` (from the start).
 */
export function parsePageRanges(text: string, pageCount: number): RangeResult {
  const items = text
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
  if (items.length === 0) return { ok: false, error: 'Enter at least one page or range.' };

  const groups: number[][] = [];
  for (const item of items) {
    const match = /^(\d*)(?:\s*(-)\s*(\d*))?$/.exec(item);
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
