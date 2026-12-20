import { describe, expect, it } from 'vitest';
import { handOff, takeHandoff } from './handoff';

describe('handoff', () => {
  it('gives the files to the first taker only', () => {
    const file = new File(['%PDF'], 'a.pdf', { type: 'application/pdf' });
    handOff([file]);
    expect(takeHandoff()).toEqual([file]);
    expect(takeHandoff()).toEqual([]);
  });
});
