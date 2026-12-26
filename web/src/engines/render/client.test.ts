import { describe, expect, it } from 'vitest';
import { renderSlots } from './client';

const MB = 1024 * 1024;

describe('renderSlots', () => {
  it('gives a large document, or large pages, fewer workers, and always one', () => {
    // On a computer (1 GB for the batch's workers), with three workers.
    expect(renderSlots(1 * MB, 1_000_000, 3)).toBe(3);
    expect(renderSlots(100 * MB, 1_000_000, 3)).toBe(3);
    expect(renderSlots(250 * MB, 1_000_000, 3)).toBe(1);
    // A small file of A2 drawings at 300 dpi: about 35 megapixels a page.
    expect(renderSlots(2 * MB, 35_000_000, 3)).toBe(3);
    expect(renderSlots(2 * MB, 50_000_000, 3)).toBe(2);
  });
});
