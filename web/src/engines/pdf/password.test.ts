import { describe, expect, it } from 'vitest';
import { preparePassword } from './password';

describe('preparePassword', () => {
  it('keeps ASCII as typed', () => {
    expect(preparePassword('Open Sesame 1!')).toBe('Open Sesame 1!');
  });

  it('maps non-ASCII spaces to a space and drops invisible characters', () => {
    expect(preparePassword('a\u00A0b\u3000c')).toBe('a b c');
    expect(preparePassword('pa\u00ADss\u200Dword')).toBe('password');
  });

  it('normalizes compatibility forms (NFKC)', () => {
    expect(preparePassword('\uFF21\uFF22')).toBe('AB'); // full-width letters
    expect(preparePassword('e\u0301')).toBe('\u00E9');
  });
});
