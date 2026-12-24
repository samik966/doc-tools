import { describe, expect, it } from 'vitest';
import { describePictures, describeSaving } from './saving';

const result = (
  smaller: boolean,
  counts?: {
    found: number;
    replaced: number;
    grayed?: number;
    unreadable?: number;
    complete?: boolean;
  },
) => ({
  data: new Uint8Array(),
  before: 1000,
  smaller,
  ...(counts && { pictures: { complete: true, grayed: 0, unreadable: 0, ...counts } }),
});

describe('describeSaving', () => {
  it('rounds the saving down to whole percent', () => {
    expect(describeSaving(1000, 679, true)).toBe('32% smaller');
    expect(describeSaving(1000, 995, true)).toBe('less than 1% smaller');
  });

  it('says when the original is returned', () => {
    expect(describeSaving(1000, 1000, false)).toBe('already compact: this is the original file');
  });
});

describe('describePictures', () => {
  it('counts the pictures made smaller', () => {
    expect(describePictures(result(true, { found: 14, replaced: 12 }))).toBe(
      '12 of 14 pictures made smaller; the others were already compact.',
    );
    expect(describePictures(result(true, { found: 3, replaced: 3 }))).toBe(
      'All 3 pictures were made smaller.',
    );
    expect(describePictures(result(true, { found: 1, replaced: 1 }))).toBe(
      'Its picture was made smaller.',
    );
  });

  it('says why nothing got smaller', () => {
    expect(describePictures(result(false, { found: 0, replaced: 0 }))).toMatch(
      /^It has no pictures this tool can shrink/,
    );
    expect(describePictures(result(false, { found: 2, replaced: 0 }))).toBe(
      'Its 2 pictures are already this size or smaller at this quality, so they were kept as they are.',
    );
    expect(describePictures(result(false))).toMatch(/pictures were kept as they are/);
    expect(describePictures(result(false, { found: 3, replaced: 3 }))).toBe(
      "3 of 3 pictures changed, but the file as a whole didn't get smaller, so this is the original.",
    );
  });

  it('names pictures turned black and white', () => {
    expect(describePictures(result(true, { found: 3, replaced: 3, grayed: 3 }))).toBe(
      'All 3 pictures turned black and white.',
    );
    expect(describePictures(result(true, { found: 3, replaced: 3, grayed: 2 }))).toBe(
      '2 of 3 pictures turned black and white; 1 more made smaller.',
    );
  });

  it("doesn't call pictures the browser couldn't read missing", () => {
    expect(describePictures(result(false, { found: 0, replaced: 0, unreadable: 2 }))).toBe(
      "This browser couldn't read its 2 pictures, so they were kept as they are.",
    );
  });

  it("doesn't call pages it couldn't measure picture-free", () => {
    expect(describePictures(result(false, { found: 0, replaced: 0, complete: false }))).toBe(
      'Its pages are too complex to measure the size its pictures are shown at, so they were kept as they are.',
    );
  });

  it('says nothing more for a smaller file with pictures kept on purpose', () => {
    expect(describePictures(result(true))).toBeUndefined();
  });
});
