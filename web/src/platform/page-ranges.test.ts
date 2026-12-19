import { describe, expect, it } from 'vitest';
import { chunkPages, formatPages, parsePageRanges } from './page-ranges';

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

describe('chunkPages', () => {
  it('splits into fixed-size groups', () => {
    expect(chunkPages(5, 2)).toEqual([[0, 1], [2, 3], [4]]);
    expect(chunkPages(2, 0)).toEqual([[0], [1]]);
    expect(chunkPages(0, 3)).toEqual([]);
  });
});

describe('formatPages', () => {
  it('collapses runs', () => {
    expect(formatPages([0, 1, 2, 4, 6, 7])).toBe('1-3, 5, 7-8');
    expect(formatPages([3])).toBe('4');
    expect(formatPages([2, 1])).toBe('3, 2');
  });
});
