import { describe, expect, it } from 'vitest';
import type { ConvertReport } from '@/engines/pdf-docx/client';
import { describeDifferences, describePages } from './report';

const report = (over: Partial<ConvertReport> = {}): ConvertReport => ({
  pages: 2,
  scanned: 0,
  unknown: 0,
  turned: 0,
  skewed: 0,
  unreadable: 0,
  overBudget: 0,
  ...over,
});

describe('describePages', () => {
  it('counts pages', () => {
    expect(describePages(report({ pages: 1 }))).toBe('1 page');
    expect(describePages(report())).toBe('2 pages');
  });
});

describe('describeDifferences', () => {
  it('says nothing for a faithful conversion', () => {
    expect(describeDifferences(report())).toEqual([]);
  });
  it('names what is left out', () => {
    expect(
      describeDifferences(
        report({ scanned: 1, turned: 3, unknown: 1, skewed: 1, unreadable: 2, overBudget: 4 }),
      ),
    ).toEqual([
      '1 page is scanned and kept as a picture, with no text to edit.',
      '3 characters are set at an angle and left out.',
      '1 picture is set at an angle and left out.',
      "2 pictures are in a form this tool can't read, and left out.",
      '4 pictures are left out to stay within memory, once the pictures kept reached the limit for one conversion. Splitting the PDF and converting the parts keeps more of them.',
      "1 character couldn't be read: the PDF's fonts don't say what they are.",
    ]);
  });
  it('explains a PDF that is all scans', () => {
    expect(describeDifferences(report({ scanned: 2 }))).toEqual([
      'This PDF is scanned: its pages come across as pictures, with no text to edit.',
    ]);
  });
});
