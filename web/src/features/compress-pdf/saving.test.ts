import { describe, expect, it } from 'vitest';
import { describeSaving } from './saving';

describe('describeSaving', () => {
  it('rounds the saving down to whole percent', () => {
    expect(describeSaving(1000, 679, true)).toBe('32% smaller');
    expect(describeSaving(1000, 995, true)).toBe('less than 1% smaller');
  });

  it('says when the original is returned', () => {
    expect(describeSaving(1000, 1000, false)).toBe('already compact: this is the original file');
  });
});
