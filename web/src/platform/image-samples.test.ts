import { describe, expect, it } from 'vitest';
import { splitChannels } from './image-samples';

describe('splitChannels', () => {
  it('drops alpha when every pixel is opaque', () => {
    expect(splitChannels(new Uint8Array([1, 2, 3, 255, 4, 5, 6, 255]))).toEqual({
      rgb: new Uint8Array([1, 2, 3, 4, 5, 6]),
    });
  });

  it('keeps alpha when any pixel is translucent', () => {
    expect(splitChannels(new Uint8Array([1, 2, 3, 255, 4, 5, 6, 0]))).toEqual({
      rgb: new Uint8Array([1, 2, 3, 4, 5, 6]),
      alpha: new Uint8Array([255, 0]),
    });
  });
});
