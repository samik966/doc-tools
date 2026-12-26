import { describe, expect, it } from 'vitest';
import { rowsBetween } from './useNearRows';

describe('rowsBetween', () => {
  // Rows of 100 px: 0–100, 100–200, 200–300, 300–400.
  const ends = [100, 200, 300, 400];

  it('finds the rows overlapping a span', () => {
    expect(rowsBetween(ends, 150, 250)).toEqual({ first: 1, last: 2 });
    expect(rowsBetween(ends, 0, 100)).toEqual({ first: 0, last: 0 });
    expect(rowsBetween(ends, 100, 101)).toEqual({ first: 1, last: 1 });
  });

  it('clamps to the list', () => {
    expect(rowsBetween(ends, -500, 5000)).toEqual({ first: 0, last: 3 });
  });

  it('finds none outside the list, or in an empty one', () => {
    const below = rowsBetween(ends, 500, 900);
    expect(below.last).toBeLessThan(below.first);
    const empty = rowsBetween([], 0, 900);
    expect(empty.last).toBeLessThan(empty.first);
  });

  it('works on rows of different heights', () => {
    expect(rowsBetween([50, 400, 450], 60, 420)).toEqual({ first: 1, last: 2 });
  });
});
