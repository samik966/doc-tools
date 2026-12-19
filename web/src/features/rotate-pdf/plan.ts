import { parsePageRanges } from '@/platform/page-ranges';

export type Scope = 'all' | 'some';

export type Plan = { ok: true; turns: number[]; pages: number } | { ok: false; error: string };

/** Quarter turns for every page: `turns` on the selected ones, 0 elsewhere. */
export function planRotation(turns: number, scope: Scope, ranges: string, count: number): Plan {
  if (scope === 'all') return { ok: true, turns: Array(count).fill(turns), pages: count };
  const parsed = parsePageRanges(ranges, count);
  if (!parsed.ok) return parsed;
  const selected = new Set(parsed.groups.flat());
  return {
    ok: true,
    turns: Array.from({ length: count }, (_, i) => (selected.has(i) ? turns : 0)),
    pages: selected.size,
  };
}
