import { describe, expect, it } from 'vitest';
import { renderSlots } from './client';

const MB = 1024 * 1024;

describe('renderSlots', () => {
  it('gives a large document fewer workers, and always one', () => {
    expect(renderSlots(1 * MB, 3)).toBe(3);
    expect(renderSlots(100 * MB, 4)).toBe(3);
    expect(renderSlots(150 * MB, 4)).toBe(2);
    expect(renderSlots(250 * MB, 4)).toBe(1);
    expect(renderSlots(0, 2)).toBe(2);
  });
});
