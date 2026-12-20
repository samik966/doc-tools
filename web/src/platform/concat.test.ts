import { describe, expect, it } from 'vitest';
import { concat } from './concat';

describe('concat', () => {
  it('joins buffers and records their lengths', () => {
    const { data, lengths } = concat([
      new Uint8Array([1, 2]),
      new Uint8Array([3]).buffer,
      new Uint8Array(),
    ]);
    expect([...data]).toEqual([1, 2, 3]);
    expect([...lengths]).toEqual([2, 1, 0]);
  });
});
