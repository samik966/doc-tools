import { describe, expect, it } from 'vitest';
import { toRgba } from './picture-jpeg';

describe('toRgba', () => {
  it('spreads gray to three channels, opaque', () => {
    expect(Array.from(toRgba(new Uint8Array([0, 200]), true))).toEqual([
      0, 0, 0, 255, 200, 200, 200, 255,
    ]);
  });

  it('adds opaque alpha to RGB', () => {
    expect(Array.from(toRgba(new Uint8Array([1, 2, 3, 4, 5, 6]), false))).toEqual([
      1, 2, 3, 255, 4, 5, 6, 255,
    ]);
  });
});
