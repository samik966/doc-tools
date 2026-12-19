import { chunkPages, formatPages, parsePageRanges } from '@/platform/page-ranges';

export type Mode = 'every' | 'ranges';

export type Plan = { ok: true; groups: number[][]; names: string[] } | { ok: false; error: string };

/** Which pages go into which output file, and what each file is called. */
export function planSplit(mode: Mode, input: string, pageCount: number, base: string): Plan {
  let groups: number[][];
  if (mode === 'every') {
    const size = Number(input);
    if (!Number.isInteger(size) || size < 1)
      return { ok: false, error: 'Enter a whole number of pages.' };
    groups = chunkPages(pageCount, size);
  } else {
    const parsed = parsePageRanges(input, pageCount);
    if (!parsed.ok) return parsed;
    groups = parsed.groups;
  }
  const names = groups.map((g) => `${base}-p${formatPages(g).replaceAll(', ', '_')}.pdf`);
  return { ok: true, groups, names };
}
