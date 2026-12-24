import { describe, expect, it } from 'vitest';
import { sizeFromHeader } from './image-size';

const view = (bytes: number[]) => new DataView(new Uint8Array(bytes).buffer);
const ascii = (text: string) => [...text].map((c) => c.charCodeAt(0));
const be32 = (n: number) => [n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
const le16 = (n: number) => [n & 255, n >>> 8];
const le32 = (n: number) => [...le16(n & 0xffff), ...le16(n >>> 16)];

describe('sizeFromHeader', () => {
  it('reads PNG', () => {
    const png = [0x89, ...ascii('PNG'), 13, 10, 26, 10, ...be32(13), ...ascii('IHDR')];
    expect(sizeFromHeader(view([...png, ...be32(4000), ...be32(3000)]))).toEqual([4000, 3000]);
  });

  it('reads JPEG past its metadata', () => {
    const app1 = [0xff, 0xe1, 0, 6, 1, 2, 3, 4];
    const sof = [0xff, 0xc2, 0, 17, 8, ...[3000 >> 8, 3000 & 255], ...[4000 >> 8, 4000 & 255], 3];
    expect(sizeFromHeader(view([0xff, 0xd8, ...app1, ...sof, 0, 0, 0, 0]))).toEqual([4000, 3000]);
  });

  it('reads GIF, BMP and each kind of WebP', () => {
    expect(sizeFromHeader(view([...ascii('GIF89a'), ...le16(640), ...le16(480)]))).toEqual([
      640, 480,
    ]);
    const bmp = [
      ...ascii('BM'),
      ...new Array(12).fill(0),
      ...le32(40),
      ...le32(800),
      ...le32(-600),
    ];
    expect(sizeFromHeader(view(bmp))).toEqual([800, 600]);

    const riff = (chunk: string, body: number[]) => [
      ...ascii('RIFF'),
      0,
      0,
      0,
      0,
      ...ascii('WEBP'),
      ...ascii(chunk),
      ...body,
    ];
    const lossy = riff('VP8 ', [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, ...le16(1920), ...le16(1080)]);
    expect(sizeFromHeader(view(lossy))).toEqual([1920, 1080]);
    const bits = (1920 - 1) | ((1080 - 1) << 14);
    expect(sizeFromHeader(view(riff('VP8L', [0, 0, 0, 0, 0x2f, ...le32(bits)])))).toEqual([
      1920, 1080,
    ]);
    const x = riff('VP8X', [
      0,
      0,
      0,
      0,
      0,
      0,
      0,
      0,
      ...le32(1919).slice(0, 3),
      ...le32(1079).slice(0, 3),
    ]);
    expect(sizeFromHeader(view(x))).toEqual([1920, 1080]);
  });

  it('gives up on a header cut short', () => {
    expect(
      sizeFromHeader(view([...ascii('BM'), ...new Array(12).fill(0), ...le32(40), 1, 2])),
    ).toBeUndefined();
  });

  it('gives up on other formats', () => {
    expect(sizeFromHeader(view([0, 0, 0, 0x18, ...ascii('ftypheic')]))).toBeUndefined();
  });
});
