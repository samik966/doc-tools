import { describe, expect, it } from 'vitest';
import { isAnimated, readOrientation, sniffImage, stripMetadata } from './metadata';

const seg = (marker: number, body: number[]) => [
  0xff,
  marker,
  (body.length + 2) >> 8,
  (body.length + 2) & 0xff,
  ...body,
];
const ascii = (s: string) => [...s].map((c) => c.charCodeAt(0));
/** Exif TIFF data, little-endian, IFD0 holding the orientation and one more tag. */
const tiff = (orientation: number) => [
  ...ascii('II'),
  0x2a,
  0,
  8,
  0,
  0,
  0,
  2,
  0,
  ...[0x0f, 0x01, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0], // Make, ASCII
  ...[0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0], // Orientation
  0,
  0,
  0,
  0,
];
const SOS = [0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9];
const jpeg = (...segments: number[][]) => new Uint8Array([0xff, 0xd8, ...segments.flat(), ...SOS]);

describe('sniffImage', () => {
  it('knows JPEG, PNG and WebP by their first bytes', () => {
    expect(sniffImage(jpeg())).toBe('jpeg');
    expect(sniffImage(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))).toBe(
      'png',
    );
    expect(sniffImage(new Uint8Array([...ascii('RIFF'), 0, 0, 0, 0, ...ascii('WEBP')]))).toBe(
      'webp',
    );
    expect(sniffImage(new Uint8Array(ascii('GIF89a')))).toBeUndefined();
  });
});

describe('stripMetadata, JPEG', () => {
  const jfif = seg(0xe0, ascii('JFIF\0'));
  const icc = seg(0xe2, [...ascii('ICC_PROFILE\0'), 1, 1]);
  const adobe = seg(0xee, ascii('Adobe'));
  const dqt = seg(0xdb, [0, 1, 2]);

  it('drops Exif, XMP, IPTC and comments; keeps JFIF, ICC, Adobe and the image', () => {
    const input = jpeg(
      jfif,
      seg(0xe1, [...ascii('Exif\0\0'), ...tiff(1)]),
      seg(0xe1, ascii('http://ns.adobe.com/xap/1.0/\0<x/>')),
      icc,
      seg(0xed, ascii('Photoshop 3.0\0')),
      seg(0xfe, ascii('a comment')),
      adobe,
      dqt,
    );
    expect(Array.from(stripMetadata(input) ?? [])).toEqual([
      0xff,
      0xd8,
      ...jfif,
      ...icc,
      ...adobe,
      ...dqt,
      ...SOS,
    ]);
  });

  it('takes the orientation from the first Exif', () => {
    const exif = (o: number) => seg(0xe1, [...ascii('Exif\0\0'), ...tiff(o)]);
    const out = stripMetadata(jpeg(jfif, exif(6), exif(1), dqt)) as Uint8Array;
    const at = 2 + jfif.length;
    expect(readOrientation(out.subarray(at + 10, at + 36))).toBe(6);
  });

  it("drops JFIF's own thumbnail", () => {
    const header = [...ascii('JFIF\0'), 1, 2, 0, 0, 1, 0, 1];
    const withThumb = seg(0xe0, [...header, 2, 1, ...new Array(6).fill(9)]);
    expect(Array.from(stripMetadata(jpeg(withThumb, dqt)) ?? [])).toEqual(
      Array.from(jpeg(seg(0xe0, [...header, 0, 0]), dqt)),
    );
  });

  it('drops an APP14 that is not Adobe', () => {
    const other = seg(0xee, ascii('Private data'));
    expect(Array.from(stripMetadata(jpeg(jfif, other, dqt)) ?? [])).toEqual(
      Array.from(jpeg(jfif, dqt)),
    );
  });

  it('drops a JFXX thumbnail', () => {
    const jfxx = seg(0xe0, [...ascii('JFXX\0'), 0x10, 1, 2, 3]);
    expect(Array.from(stripMetadata(jpeg(jfif, jfxx, dqt)) ?? [])).toEqual(
      Array.from(jpeg(jfif, dqt)),
    );
  });

  it('keeps the orientation as the only Exif field', () => {
    const out = stripMetadata(jpeg(jfif, seg(0xe1, [...ascii('Exif\0\0'), ...tiff(6)]), dqt));
    expect(out).toBeDefined();
    const bytes = out as Uint8Array;
    // JFIF first, then the new APP1.
    const at = 2 + jfif.length;
    expect(Array.from(bytes.subarray(at, at + 2))).toEqual([0xff, 0xe1]);
    const app1 = bytes.subarray(at + 2, at + 2 + 32);
    expect(readOrientation(app1.subarray(8))).toBe(6);
    expect(String.fromCharCode(...app1.subarray(2, 6))).toBe('Exif');
    // The new segment: its marker, then the 34 bytes its length counts.
    expect(bytes.length).toBe(2 + 36 + jfif.length + dqt.length + SOS.length);
  });

  it("gives up on a file it can't follow", () => {
    expect(stripMetadata(new Uint8Array([0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff]))).toBeUndefined();
  });

  it('drops what follows the End of Image', () => {
    const input = new Uint8Array([...jpeg(jfif, dqt), ...ascii('ftypmp42 a video')]);
    expect(Array.from(stripMetadata(input) ?? [])).toEqual(Array.from(jpeg(jfif, dqt)));
  });

  it('follows several scans, stuffed bytes and restart markers', () => {
    const scan = (data: number[]) => [0xff, 0xda, 0, 2, ...data];
    const body = [
      ...scan([1, 0xff, 0x00, 2, 0xff, 0xd0, 3]),
      ...seg(0xc4, [9]), // a table between scans
      ...scan([4, 0xff, 0xff, 0xff, 0xd1, 5]),
    ];
    const input = new Uint8Array([0xff, 0xd8, ...jfif, ...body, 0xff, 0xd9, 7, 7]);
    expect(Array.from(stripMetadata(input) ?? [])).toEqual([
      0xff,
      0xd8,
      ...jfif,
      ...body,
      0xff,
      0xd9,
    ]);
  });

  it('gives up when the image data has no end', () => {
    expect(stripMetadata(new Uint8Array([0xff, 0xd8, 0xff, 0xda, 0, 2, 1, 2, 3]))).toBeUndefined();
  });
});

describe('readOrientation', () => {
  it('reads either byte order', () => {
    expect(readOrientation(new Uint8Array(tiff(8)))).toBe(8);
    const big = [
      ...ascii('MM'),
      0,
      0x2a,
      0,
      0,
      0,
      8,
      0,
      1,
      0x01,
      0x12,
      0,
      3,
      0,
      0,
      0,
      1,
      0,
      3,
      0,
      0,
    ];
    expect(readOrientation(new Uint8Array(big))).toBe(3);
  });
});

describe('stripMetadata, PNG', () => {
  const chunk = (type: string, data: number[]) => [
    0,
    0,
    0,
    data.length,
    ...ascii(type),
    ...data,
    1,
    2,
    3,
    4,
  ];
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  const ihdr = chunk('IHDR', [0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
  const iccp = chunk('iCCP', [1, 2]);
  const idat = chunk('IDAT', [9, 9]);
  const iend = chunk('IEND', []);

  it('keeps only the chunks that draw the image', () => {
    const input = new Uint8Array([
      ...sig,
      ...ihdr,
      ...chunk('tEXt', ascii('Author\0me')),
      ...iccp,
      ...chunk('tIME', [7, 7, 7, 7, 7, 7, 7]),
      ...chunk('caBX', [5, 5]), // provenance
      ...chunk('prVt', [6]), // a private chunk
      ...idat,
      ...chunk('iTXt', ascii('x')),
      ...iend,
    ]);
    expect(Array.from(stripMetadata(input) ?? [])).toEqual([
      ...sig,
      ...ihdr,
      ...iccp,
      ...idat,
      ...iend,
    ]);
  });

  it('knows an animated PNG by acTL before its image data', () => {
    expect(
      isAnimated(
        new Uint8Array([...sig, ...ihdr, ...chunk('acTL', [0, 0, 0, 2, 0, 0, 0, 0]), ...idat]),
      ),
    ).toBe(true);
    expect(isAnimated(new Uint8Array([...sig, ...ihdr, ...idat, ...chunk('acTL', [])]))).toBe(
      false,
    );
  });

  it("can't tell from first bytes that end before acTL or the image data", () => {
    const iccp = [0, 0, 0x20, 0, ...ascii('iCCP')]; // 8 KB, cut off
    expect(isAnimated(new Uint8Array([...sig, ...ihdr, ...iccp]))).toBeUndefined();
  });

  it('leaves a PNG with an unknown critical chunk to be re-encoded', () => {
    const input = new Uint8Array([...sig, ...chunk('CgBI', [1]), ...ihdr, ...idat, ...iend]);
    expect(stripMetadata(input)).toBeUndefined();
  });

  it('leaves a PNG with eXIf to be re-encoded', () => {
    const input = new Uint8Array([...sig, ...ihdr, ...chunk('eXIf', [1]), ...idat, ...iend]);
    expect(stripMetadata(input)).toBeUndefined();
  });
});

describe('stripMetadata, WebP', () => {
  const chunk = (fourcc: string, data: number[]) => [
    ...ascii(fourcc),
    data.length,
    0,
    0,
    0,
    ...data,
    ...(data.length % 2 ? [0] : []),
  ];
  const riff = (...chunks: number[][]) => {
    const body = [...ascii('WEBP'), ...chunks.flat()];
    return new Uint8Array([...ascii('RIFF'), body.length, 0, 0, 0, ...body]);
  };
  const vp8x = (flags: number) => chunk('VP8X', [flags, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
  const image = chunk('VP8L', [1, 2, 3]);

  it('keeps a simple WebP as it is', () => {
    const simple = riff(image);
    expect(stripMetadata(simple)).toEqual(simple);
  });

  it('drops XMP and Exif, clears their flags and fixes the size', () => {
    const out = stripMetadata(
      riff(
        vp8x(0x2c),
        chunk('ICCP', [7, 7]),
        image,
        chunk('EXIF', tiff(1)),
        chunk('XMP ', [1]),
        chunk('C2PA', [2]),
      ),
    );
    expect(Array.from(out ?? [])).toEqual(
      Array.from(riff(vp8x(0x20), chunk('ICCP', [7, 7]), image)),
    );
  });

  it('keeps the orientation as the only Exif field', () => {
    const out = stripMetadata(
      riff(vp8x(0x08), image, chunk('EXIF', [...ascii('Exif\0\0'), ...tiff(6)])),
    );
    const bytes = out as Uint8Array;
    expect(bytes[20]).toBe(0x08);
    const exif = bytes.subarray(12 + 18 + image.length);
    expect(String.fromCharCode(...exif.subarray(0, 4))).toBe('EXIF');
    expect(readOrientation(exif.subarray(8))).toBe(6);
    expect(new DataView(bytes.buffer).getUint32(4, true)).toBe(bytes.length - 8);
  });

  it("gives up on a file it can't follow", () => {
    expect(stripMetadata(riff(vp8x(0), [...ascii('VP8L'), 99, 0, 0, 0]))).toBeUndefined();
  });

  it('gives up on a simple WebP that holds metadata', () => {
    expect(stripMetadata(riff(image, chunk('EXIF', tiff(1))))).toBeUndefined();
  });

  it('knows an animated WebP', () => {
    expect(isAnimated(riff(vp8x(0x02), image))).toBe(true);
    expect(isAnimated(riff(vp8x(0x10), image))).toBe(false);
  });
});
