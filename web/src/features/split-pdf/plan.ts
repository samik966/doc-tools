import { parsePageRanges } from '@/platform/page-ranges';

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
  return { ok: true, groups, names: uniqueNames(groups.map((g) => `${base}-p${span(g)}.pdf`)) };
}

/** Consecutive groups of `size` pages; the last may be shorter. */
function chunkPages(pageCount: number, size: number): number[][] {
  const groups: number[][] = [];
  for (let start = 0; start < pageCount; start += size) {
    groups.push(Array.from({ length: Math.min(size, pageCount - start) }, (_, i) => start + i));
  }
  return groups;
}

/** "3" or "3-7" (or "7-3"): every group is a run of consecutive pages. */
function span(group: number[]): string {
  const first = (group[0] ?? 0) + 1;
  const last = (group[group.length - 1] ?? 0) + 1;
  return first === last ? `${first}` : `${first}-${last}`;
}

/** Repeated names get "-2", "-3"… so no ZIP entry overwrites another. */
function uniqueNames(names: string[]): string[] {
  const seen = new Map<string, number>();
  return names.map((name) => {
    const n = (seen.get(name) ?? 0) + 1;
    seen.set(name, n);
    return n === 1 ? name : name.replace(/\.pdf$/, `-${n}.pdf`);
  });
}
