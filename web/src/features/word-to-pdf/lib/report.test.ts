import { describe, expect, it } from 'vitest';
import type { ConvertReport } from '@/engines/docx/client';
import { describeDifferences, describePages } from './report';

const report = (over: Partial<ConvertReport> = {}): ConvertReport => ({
  pages: 1,
  missing: 0,
  pictures: 0,
  tables: 0,
  equations: 0,
  footnotes: 0,
  numberFormats: 0,
  headers: 0,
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
          headers: 2,
          numberFormats: 4,
          tables: 1,
          missing: 5,
        }),
      ),
    ).toEqual([
      "Aptos isn't available here, so Liberation Sans is used. Line breaks may differ.",
      'Not included yet: 2 pictures, 1 equation, 3 footnotes and 2 headers or footers.',
      '1 table is shown as plain text, cell by cell.',
      "4 list numbers use a numbering style that isn't supported and show as 1, 2, 3.",
      '5 characters have no matching font and show as boxes.',
    ]);
  });
  it('joins two items without a comma', () => {
    expect(describeDifferences(report({ pictures: 1, footnotes: 1 }))).toEqual([
      'Not included yet: 1 picture and 1 footnote.',
    ]);
  });
});
