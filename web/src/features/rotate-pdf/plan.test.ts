import { describe, expect, it } from 'vitest';
import { planRotation } from './plan';

describe('planRotation', () => {
  it('turns every page', () => {
    expect(planRotation(1, 'all', '', 3)).toEqual({ ok: true, turns: [1, 1, 1], pages: 3 });
  });

  it('turns only the selected pages, once each', () => {
    expect(planRotation(2, 'some', '1, 3-4, 4', 5)).toEqual({
      ok: true,
      turns: [2, 0, 2, 2, 0],
      pages: 3,
    });
    expect(planRotation(2, 'some', '6', 5).ok).toBe(false);
  });
});
