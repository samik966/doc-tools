import { parsePageRanges } from '@/platform/page-ranges';

export type Selection = 'all' | 'some';

export type Plan =
  | {
      ok: true;
      /** 0-based page indices, in output order. */
      pages: number[];
      names: string[];
      /** Pixel size of the first selected page. */
      first: { width: number; height: number };
    }
  | { ok: false; error: string };

/**
 * Canvas limits that hold in every current browser. The renderer's own
 * limits are higher (`engine/crates/pdf-render`); the worker reports a
 * canvas the browser refuses anyway.
 */
const MAX_SIDE = 16_384;
const MAX_PIXELS = 50_000_000;

/** Pixel size of a page of `points` at `dpi`, truncated as the renderer does. */
export function pixelSize([w, h]: [number, number], dpi: number) {
  return { width: Math.trunc((w * dpi) / 72), height: Math.trunc((h * dpi) / 72) };
}

/**
 * Pages to render, one file name each (`<base>-<page>.<ext>`, page numbers
 * padded to the same width), checked against the canvas limits.
 */
export function planImages(
  selection: Selection,
  ranges: string,
  sizes: [number, number][],
  dpi: number,
  ext: string,
  base: string,
): Plan {
  let pages = sizes.map((_, i) => i);
  if (selection === 'some') {
    const parsed = parsePageRanges(ranges, sizes.length);
    if (!parsed.ok) return parsed;
    pages = [...new Set(parsed.groups.flat())];
  }
  for (const page of pages) {
    const size = sizes[page];
    if (!size) return { ok: false, error: 'Select at least one page.' };
    const { width, height } = pixelSize(size, dpi);
    if (width > MAX_SIDE || height > MAX_SIDE || width * height > MAX_PIXELS) {
      return {
        ok: false,
        error: `Page ${page + 1} would be ${width} × ${height} pixels, more than a browser can create. Choose a lower resolution.`,
      };
    }
  }
  const [firstPage] = pages;
  const firstSize = firstPage === undefined ? undefined : sizes[firstPage];
  if (!firstSize) return { ok: false, error: 'Select at least one page.' };
  const digits = String(sizes.length).length;
  const names = pages.map((p) => `${base}-${String(p + 1).padStart(digits, '0')}.${ext}`);
  return { ok: true, pages, names, first: pixelSize(firstSize, dpi) };
}
