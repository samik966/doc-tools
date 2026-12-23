import { describe, expect, it } from 'vitest';
import { limitText, tooLarge } from './limits';

const MB = 1024 * 1024;
const file = (name: string, size: number) => ({ name, size }) as File;

describe('tooLarge', () => {
  it('accepts files up to the limit', () => {
    expect(tooLarge([file('a.pdf', 100 * MB)], 100 * MB)).toBeUndefined();
  });

  it('names a single file that is too large, with its size and the limit', () => {
    expect(tooLarge([file('a.pdf', 101 * MB)], 100 * MB)).toBe(
      'a.pdf is 101 MB. Files up to 100 MB work on this device.',
    );
  });

  it('counts several files together', () => {
    expect(tooLarge([file('a.pdf', 60 * MB), file('b.pdf', 60 * MB)], 100 * MB)).toBe(
      'Together these files are 120 MB. Up to 100 MB at once works on this device.',
    );
  });
});

describe('limitText', () => {
  it('rounds to whole megabytes', () => {
    expect(limitText(250 * MB)).toBe('250 MB');
  });
});
