export type Plan =
  | { ok: true; firstPage: number; start: number; pages: number }
  | { ok: false; field: 'from' | 'start'; error: string };

const WHOLE = /^\d+$/;

/**
 * Check the 1-based "number from page" and the starting number against the
 * document's page count. `firstPage` comes back 0-based for the engine.
 */
export function planNumbers(fromPage: string, startAt: string, count: number): Plan {
  const from = fromPage.trim();
  const start = startAt.trim();
  if (!WHOLE.test(from) || Number(from) < 1) {
    return { ok: false, field: 'from', error: 'Enter a page number, e.g. 2 to skip a cover page.' };
  }
  if (Number(from) > count) {
    return {
      ok: false,
      field: 'from',
      error: `The file has ${count} page${count === 1 ? '' : 's'}.`,
    };
  }
  if (!WHOLE.test(start) || Number(start) > 999_999) {
    return { ok: false, field: 'start', error: 'Enter a whole number from 0 to 999999.' };
  }
  const firstPage = Number(from) - 1;
  return { ok: true, firstPage, start: Number(start), pages: count - firstPage };
}
