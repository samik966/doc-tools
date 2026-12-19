import { describe, expect, it } from 'vitest';
import { deflate, splitChannels } from './image-samples';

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

describe('deflate', () => {
  it('produces a zlib stream that inflates back', async () => {
    const data = new TextEncoder().encode('abcabcabcabc');
    const packed = await deflate(data);
    expect(packed[0]).toBe(0x78); // zlib header, not raw deflate
    const back = new Blob([packed as Uint8Array<ArrayBuffer>])
      .stream()
      .pipeThrough(new DecompressionStream('deflate'));
    expect(new Uint8Array(await new Response(back).arrayBuffer())).toEqual(data);
  });
});
