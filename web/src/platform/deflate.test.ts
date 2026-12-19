import { describe, expect, it } from 'vitest';
import { deflate } from './deflate';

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
