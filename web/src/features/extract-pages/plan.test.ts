import { describe, expect, it } from 'vitest';
import { planPages } from './plan';

describe('planPages', () => {
  it('keeps pages in the order typed', () => {
    expect(planPages('keep', '3, 1-2, 1', 4)).toEqual({ ok: true, pages: [2, 0, 1, 0] });
  });

  it('deletes pages and keeps the rest in order', () => {
    expect(planPages('delete', '2, 4-', 5)).toEqual({ ok: true, pages: [0, 2] });
  });

  it('refuses to delete every page or unknown pages', () => {
    expect(planPages('delete', '1-3', 3)).toEqual({
      ok: false,
      error: 'That removes every page. Leave at least one.',
    });
    expect(planPages('keep', '9', 3).ok).toBe(false);
  });
});
