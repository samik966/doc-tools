/**
 * Which CJK font slices the build has (ADR 0022): `vite/cjk-fonts.ts`
 * defines them as hex runs such as `22,5d-60`. Noto Sans CJK has nothing in
 * the others, so they aren't built. Worker-safe.
 */
declare const __CJK_SLICES__: string;

const CJK_NAME = /^cjk-(?:regular|bold)-([0-9a-f]+)$/;

const SLICES = new Set(
  __CJK_SLICES__
    .split(',')
    .filter(Boolean)
    .flatMap((run) => {
      const [first = '', last = first] = run.split('-');
      const a = Number.parseInt(first, 16);
      return Array.from({ length: Number.parseInt(last, 16) - a + 1 }, (_, i) => a + i);
    }),
);

/** Whether a font the shape engine names exists: any but a CJK slice that wasn't built. */
export function fontBuilt(name: string): boolean {
  const slice = CJK_NAME.exec(name)?.[1];
  return slice === undefined || SLICES.has(Number.parseInt(slice, 16));
}
