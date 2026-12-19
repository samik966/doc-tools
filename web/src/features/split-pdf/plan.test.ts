import { describe, expect, it } from 'vitest';
import { planSplit } from './plan';

describe('planSplit', () => {
  it('chunks every N pages', () => {
    expect(planSplit('every', '2', 5, 'doc')).toEqual({
      ok: true,
      groups: [[0, 1], [2, 3], [4]],
      names: ['doc-p1-2.pdf', 'doc-p3-4.pdf', 'doc-p5.pdf'],
    });
    expect(planSplit('every', '1.5', 5, 'doc')).toEqual({
      ok: false,
      error: 'Enter a whole number of pages.',
    });
    expect(planSplit('every', '0', 5, 'doc').ok).toBe(false);
  });

  it('makes one file per range', () => {
    expect(planSplit('ranges', '1-2, 4', 4, 'doc')).toEqual({
      ok: true,
      groups: [[0, 1], [3]],
      names: ['doc-p1-2.pdf', 'doc-p4.pdf'],
    });
    expect(planSplit('ranges', '5', 4, 'doc').ok).toBe(false);
  });

  it('names descending and repeated ranges sensibly', () => {
    const plan = planSplit('ranges', '300-1, 1-2, 1-2', 300, 'doc');
    expect(plan.ok && plan.names).toEqual(['doc-p300-1.pdf', 'doc-p1-2.pdf', 'doc-p1-2-2.pdf']);
  });
});
