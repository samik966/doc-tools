import { describe, expect, it } from 'vitest';
import { unpack } from './packed';

describe('unpack', () => {
  it('returns each file as a view', () => {
    const packed = new Uint8Array([2, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 7, 8, 9, 5]);
    const files = unpack(packed);
    expect(files.map((f) => [...f])).toEqual([[7, 8, 9], [5]]);
    expect(files[0]?.buffer).toBe(packed.buffer);
  });

  it('handles no files', () => {
    expect(unpack(new Uint8Array(4))).toEqual([]);
  });
});
