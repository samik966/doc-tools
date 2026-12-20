import { describe, expect, it } from 'vitest';
import { planNumbers } from './plan';

describe('planNumbers', () => {
  it('numbers from the given page and number', () => {
    expect(planNumbers('1', '1', 4)).toEqual({ ok: true, firstPage: 0, start: 1, pages: 4 });
    expect(planNumbers(' 2 ', '0', 4)).toEqual({ ok: true, firstPage: 1, start: 0, pages: 3 });
  });

  it('rejects pages past the end and bad numbers', () => {
    expect(planNumbers('5', '1', 4)).toEqual({
      ok: false,
      field: 'from',
      error: 'The file has 4 pages.',
    });
    expect(planNumbers('1', 'x', 4)).toMatchObject({ ok: false, field: 'start' });
    for (const [from, start] of [
      ['0', '1'],
      ['1.5', '1'],
      ['', '1'],
      ['1', '-1'],
      ['1', '1000000'],
    ] as const) {
      expect(planNumbers(from, start, 4).ok).toBe(false);
    }
  });
});
