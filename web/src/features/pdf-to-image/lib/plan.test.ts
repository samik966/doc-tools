import { describe, expect, it } from 'vitest';
import { pixelSize, planImages } from './plan';

const A4: [number, number] = [595.28, 841.89];

describe('planImages', () => {
  it('names every page, padded to the page count', () => {
    const sizes = Array.from({ length: 12 }, () => A4);
    const plan = planImages('all', '', sizes, 150, 'png', 'doc');
    expect(plan.ok && plan.pages.length).toBe(12);
    expect(plan.ok && plan.names.slice(0, 2)).toEqual(['doc-01.png', 'doc-02.png']);
    expect(plan.ok && plan.first).toEqual({ width: 1240, height: 1753 });
  });

  it('takes selected pages once, in the order given', () => {
    const plan = planImages('some', '3, 1-2, 3', [A4, A4, A4], 72, 'jpg', 'x');
    expect(plan.ok && plan.pages).toEqual([2, 0, 1]);
    expect(plan.ok && plan.names).toEqual(['x-3.jpg', 'x-1.jpg', 'x-2.jpg']);
  });

  it('reports bad selections and oversized pages', () => {
    expect(planImages('some', '4', [A4, A4], 72, 'png', 'x')).toEqual({
      ok: false,
      error: "Page 4 doesn't exist: the file has 2 pages.",
    });
    const poster: [number, number] = [5000, 5000];
    const plan = planImages('all', '', [A4, poster], 300, 'png', 'x');
    expect(plan.ok).toBe(false);
    expect(!plan.ok && plan.error).toMatch(/^Page 2 would be 20833 × 20833 pixels/);
  });

  it('truncates pixel sizes like the renderer', () => {
    expect(pixelSize([612, 792], 300)).toEqual({ width: 2550, height: 3300 });
    expect(pixelSize([100.9, 1], 72)).toEqual({ width: 100, height: 1 });
  });
});
