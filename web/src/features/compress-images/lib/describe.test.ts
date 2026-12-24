import { describe, expect, it } from 'vitest';
import { describeImage, describeSaving } from './describe';
import { LEVELS, levelOf } from './levels';

describe('describeImage', () => {
  it('says how much smaller', () => {
    expect(describeImage({ before: 2_000_000, after: 500_000, kept: false })).toMatch(
      /75% smaller$/,
    );
  });
  it('says a kept image had only its hidden data removed', () => {
    expect(describeImage({ before: 1000, after: 900, kept: 'compact' })).toMatch(
      /already compact, only its hidden data removed$/,
    );
    expect(describeImage({ before: 1000, after: 1000, kept: 'compact' })).toBe(
      'Already compact: kept as it was',
    );
  });
  it('says why an animation was kept', () => {
    expect(describeImage({ before: 1000, after: 900, kept: 'animated' })).toMatch(
      /animation kept at its size, only its hidden data removed$/,
    );
  });
  it('says how a PNG was stored with a palette', () => {
    expect(
      describeImage({
        before: 2_000_000,
        after: 500_000,
        kept: false,
        palette: { colours: 256, exact: false },
      }),
    ).toMatch(/75% smaller, reduced to 256 colours$/);
    expect(
      describeImage({
        before: 2_000_000,
        after: 1_000_000,
        kept: false,
        palette: { colours: 12, exact: true },
      }),
    ).toMatch(/50% smaller, every pixel kept in 12 colours$/);
  });
  it('says why a PNG kept its colours', () => {
    expect(describeImage({ before: 1000, after: 900, kept: 'detailed' })).toMatch(
      /too many fine shades to reduce its colours unnoticed, so kept lossless/,
    );
  });
  it('owns up to a larger file', () => {
    expect(describeImage({ before: 1000, after: 1500, kept: false })).toMatch(/50% larger$/);
  });
});

describe('describeSaving', () => {
  it('adds up the batch', () => {
    expect(
      describeSaving([
        { before: 3000, after: 1000 },
        { before: 1000, after: 1000 },
      ]),
    ).toBe('2 images, from 3.9 KB, 50% smaller');
  });
  it('leaves the count out for one image', () => {
    expect(describeSaving([{ before: 2048, after: 1024 }])).toBe('from 2.0 KB, 50% smaller');
  });
});

describe('levelOf', () => {
  it('finds the level with the values, or none', () => {
    expect(levelOf(LEVELS.strong)).toBe('strong');
    expect(levelOf({ quality: 0.7, maxSide: 2560 })).toBeUndefined();
  });
});
