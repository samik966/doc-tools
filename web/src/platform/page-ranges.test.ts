import { describe, expect, it } from 'vitest';
import { parsePageRanges } from './page-ranges';

describe('parsePageRanges', () => {
  it('parses pages, ranges and open ends into 0-based groups', () => {
    expect(parsePageRanges('1-3, 5, 8-', 9)).toEqual({
      ok: true,
      groups: [[0, 1, 2], [4], [7, 8]],
    });
    expect(parsePageRanges('-2,4-3', 4)).toEqual({
      ok: true,
      groups: [
        [0, 1],
        [3, 2],
      ],
    });
    expect(parsePageRanges(' 2 - 3 ,, ', 3)).toEqual({ ok: true, groups: [[1, 2]] });
  });

  it('explains what is wrong', () => {
    expect(parsePageRanges('', 3)).toEqual({
      ok: false,
      error: 'Enter at least one page or range.',
    });
    expect(parsePageRanges('1-x', 3)).toEqual({
      ok: false,
      error: '"1-x" isn\'t a page or range.',
    });
    expect(parsePageRanges('-', 3)).toEqual({ ok: false, error: '"-" isn\'t a page or range.' });
    // A missing comma must not merge two numbers.
    expect(parsePageRanges('1 3', 20)).toEqual({
      ok: false,
      error: '"1 3" isn\'t a page or range.',
    });
    expect(parsePageRanges('2-4', 3)).toEqual({
      ok: false,
      error: "Page 4 doesn't exist: the file has 3 pages.",
    });
    expect(parsePageRanges('0', 1)).toEqual({
      ok: false,
      error: "Page 0 doesn't exist: the file has 1 page.",
    });
  });
});
