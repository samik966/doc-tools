import { afterEach, describe, expect, it, vi } from 'vitest';
import { canvas2d } from './image-encode';

/** A canvas that knows only the colour spaces given. */
function stubCanvas(spaces: string[]) {
  class Stub {
    getContext(_: string, options?: { colorSpace?: string }) {
      const space = options?.colorSpace ?? 'srgb';
      if (!spaces.includes(space)) throw new TypeError(`Unknown colour space ${space}`);
      return { space };
    }
  }
  vi.stubGlobal('OffscreenCanvas', Stub);
}

describe('canvas2d', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('makes a Display P3 canvas where the browser has one', () => {
    stubCanvas(['srgb', 'display-p3']);
    expect(canvas2d(4, 4, 'display-p3').context).toEqual({ space: 'display-p3' });
  });

  it('falls back to sRGB where the browser rejects Display P3', () => {
    stubCanvas(['srgb']);
    expect(canvas2d(4, 4, 'display-p3').context).toEqual({ space: 'srgb' });
  });

  it('reports a canvas it cannot make at all as too large', () => {
    stubCanvas([]);
    expect(() => canvas2d(4, 4)).toThrow('too large');
  });
});
