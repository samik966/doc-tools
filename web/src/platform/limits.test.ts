import { describe, expect, it } from 'vitest';
import { fitting, inputLimit, limitText, tooLarge, tooManyPixels } from './limits';

const MB = 1024 * 1024;
const file = (name: string, size: number) => ({ name, size }) as File;

describe('tooLarge', () => {
  it('accepts files up to the limit', () => {
    expect(tooLarge([file('a.pdf', 100 * MB)], 100 * MB)).toBeUndefined();
  });

  it('names a single file that is too large, with its size and the limit', () => {
    expect(tooLarge([file('a.pdf', 101 * MB)], 100 * MB)).toBe(
      'a.pdf is 101 MB. Files up to 100 MB work on this device.',
    );
  });

  it('counts several files together', () => {
    expect(tooLarge([file('a.pdf', 60 * MB), file('b.pdf', 60 * MB)], 100 * MB)).toBe(
      'Together these files are 120 MB. Up to 100 MB at once works on this device.',
    );
  });
});

describe('fitting', () => {
  const limit = inputLimit();
  const small = file('small.png', MB);
  const big = (name: string) => file(name, limit + MB);

  it('takes all added files or none when they count together', () => {
    expect(fitting([small], [small], 'total')).toEqual({ fit: [small], problem: undefined });
    const over = fitting([file('a.pdf', limit)], [small], 'total');
    expect(over.fit).toEqual([]);
    expect(over.problem).toMatch(/^Together these files are/);
  });

  it('keeps the files that fit when each counts alone, naming the rest', () => {
    const result = fitting([], [small, big('a.png'), big('b.png'), big('c.png')], 'each');
    expect(result.fit).toEqual([small]);
    expect(result.problem).toMatch(/^a\.png is .* 2 more are too large too\.$/);
  });
});

describe('tooManyPixels', () => {
  it('names a picture past the limit, in megapixels', () => {
    expect(tooManyPixels('a.png', [10_000, 10_000], 150_000_000)).toBeUndefined();
    expect(tooManyPixels('a.png', [20_000, 10_000], 150_000_000)).toBe(
      'a.png is 20000 × 10000 pixels (200 megapixels). Pictures up to 150 megapixels work on this device.',
    );
  });
});

describe('limitText', () => {
  it('rounds to whole megabytes', () => {
    expect(limitText(250 * MB)).toBe('250 MB');
  });
});
