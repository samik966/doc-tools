import { describe, expect, it } from 'vitest';
import type { ConvertReport } from '@/engines/docx/client';
import { describeDifferences, describePages } from './report';

const report = (over: Partial<ConvertReport> = {}): ConvertReport => ({
  pages: 1,
  missing: 0,
  pictures: 0,
  equations: 0,
  footnotes: 0,
  numberFormats: 0,
  substitutions: [],
  ...over,
});

describe('describePages', () => {
  it('counts pages', () => {
    expect(describePages(report())).toBe('1 page');
    expect(describePages(report({ pages: 4 }))).toBe('4 pages');
  });
});

describe('describeDifferences', () => {
  it('says nothing for a faithful conversion', () => {
    expect(describeDifferences(report())).toEqual([]);
  });
  it('names replaced fonts and what is left out', () => {
    expect(
      describeDifferences(
        report({
          substitutions: [{ font: 'Aptos', replacement: 'Liberation Sans' }],
          pictures: 2,
          equations: 1,
          footnotes: 3,
          numberFormats: 4,
          missing: 5,
        }),
      ),
    ).toEqual([
      "Aptos isn't available here, so Liberation Sans is used. Line breaks may differ.",
      "2 pictures are left out: charts, shapes and some image formats (EMF, WMF) aren't supported.",
      'Not included yet: 1 equation.',
      "3 notes are left out: the file doesn't hold their text.",
      "4 list numbers use a numbering style that isn't supported and show as 1, 2, 3.",
      '5 characters have no matching font and show as boxes.',
    ]);
  });
  it('counts one note in the singular', () => {
    expect(describeDifferences(report({ footnotes: 1 }))).toEqual([
      "1 note is left out: the file doesn't hold its text.",
    ]);
  });
});
