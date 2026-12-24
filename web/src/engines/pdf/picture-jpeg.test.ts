import { describe, expect, it } from 'vitest';
import { eighths, toGray, toRgba, withoutProfiles } from './picture-jpeg';

describe('toRgba', () => {
  it('spreads gray to three channels, opaque', () => {
    expect(Array.from(toRgba(new Uint8Array([0, 200]), true))).toEqual([
      0, 0, 0, 255, 200, 200, 200, 255,
    ]);
  });

  it('adds opaque alpha to RGB', () => {
    expect(Array.from(toRgba(new Uint8Array([1, 2, 3, 4, 5, 6]), false))).toEqual([
      1, 2, 3, 255, 4, 5, 6, 255,
    ]);
  });
});

describe('toGray', () => {
  it('keeps brightness by luma and leaves alpha', () => {
    const px = new Uint8ClampedArray([
      255, 0, 0, 255, 0, 255, 0, 128, 255, 255, 255, 255, 0, 0, 0, 0,
    ]);
    expect(toGray(px)).toBe(true);
    expect(Array.from(px)).toEqual([
      76, 76, 76, 255, 150, 150, 150, 128, 255, 255, 255, 255, 0, 0, 0, 0,
    ]);
  });
});

describe('toGray on gray', () => {
  it('reports no colour within rounding', () => {
    expect(toGray(new Uint8ClampedArray([10, 12, 14, 255, 200, 200, 200, 255]))).toBe(false);
  });
});

describe('withoutProfiles', () => {
  // SOI, APP0 (JFIF), APP1 (Exif), APP1 (XMP), APP2 (ICC), SOS.
  const segment = (marker: number, body: number[]) => [0xff, marker, 0, body.length + 2, ...body];
  const exif = [0x45, 0x78, 0x69, 0x66, 0, 0, 1, 2];
  const xmp = [0x68, 0x74, 0x74, 0x70];
  const icc = [...'ICC_PROFILE'].map((c) => c.charCodeAt(0)).concat([0, 1, 1]);
  const jpeg = () =>
    new Uint8Array([
      0xff,
      0xd8,
      ...segment(0xe0, [0x4a, 0x46]),
      ...segment(0xe1, exif),
      ...segment(0xe1, xmp),
      ...segment(0xe2, icc),
      0xff,
      0xda,
      0,
      2,
    ]);

  it('turns only the Exif and ICC segments into APP15', () => {
    const out = withoutProfiles(jpeg());
    const expected = jpeg();
    expected[9] = 0xef;
    expected[29] = 0xef;
    expect(Array.from(out)).toEqual(Array.from(expected));
  });

  it('leaves data that is not a JPEG alone', () => {
    const data = new Uint8Array([1, 2, 3, 4, 5, 6]);
    expect(Array.from(withoutProfiles(data))).toEqual([1, 2, 3, 4, 5, 6]);
  });
});

describe('eighths', () => {
  it('picks the smallest decoder scale that covers the target', () => {
    expect(eighths(4000, 1125)).toBe(3); // 1500 px, not 1000
    expect(eighths(4000, 1000)).toBe(2);
    expect(eighths(4000, 4000)).toBe(8);
    expect(eighths(4000, 1)).toBe(1);
  });
});
