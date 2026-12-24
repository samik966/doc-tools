import { describe, expect, it } from 'vitest';
import { isWideGamut, profileIsWide } from './gamut';

type XYZ = [number, number, number];
/** Primaries as ICC profiles state them, adapted to D50. */
const SRGB: XYZ[] = [
  [0.4361, 0.2225, 0.0139],
  [0.3851, 0.7169, 0.0971],
  [0.1431, 0.0606, 0.7141],
];
const P3: XYZ[] = [
  [0.5151, 0.2412, -0.0011],
  [0.292, 0.6922, 0.0419],
  [0.1571, 0.0666, 0.7841],
];

const bytes = (...parts: (number[] | Uint8Array | string)[]) =>
  new Uint8Array(
    parts.flatMap((p) => (typeof p === 'string' ? [...p].map((c) => c.charCodeAt(0)) : [...p])),
  );
const be32 = (n: number) => [n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
const le32 = (n: number) => be32(n).reverse();

/** A minimal RGB matrix profile: header, tag table and three XYZ tags. */
function profile(primaries: XYZ[], space = 'RGB '): Uint8Array {
  const header = new Array(128).fill(0);
  header.splice(16, 4, ...bytes(space));
  const table = [...be32(3)];
  const data: number[] = [];
  ['rXYZ', 'gXYZ', 'bXYZ'].forEach((sig, i) => {
    table.push(...bytes(sig), ...be32(128 + 4 + 36 + 20 * i), ...be32(20));
    data.push(...bytes('XYZ '), 0, 0, 0, 0);
    for (const v of primaries[i] as XYZ) data.push(...be32(Math.round(v * 65536) >>> 0));
  });
  return bytes(header, table, data);
}

async function deflate(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([data as Uint8Array<ArrayBuffer>])
    .stream()
    .pipeThrough(new CompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

const pngChunk = (kind: string, body: Uint8Array | number[]) =>
  bytes(be32(body.length), kind, [...body], [0, 0, 0, 0]);
const png = (...chunks: Uint8Array[]) =>
  bytes(
    [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
    pngChunk('IHDR', new Array(13).fill(0)),
    ...chunks,
    pngChunk('IDAT', []),
  );

/** A JPEG with the profile split across two APP2 segments, after an Exif one. */
function jpeg(icc: Uint8Array): Uint8Array {
  const segment = (marker: number, body: Uint8Array) =>
    bytes([0xff, marker, (body.length + 2) >> 8, (body.length + 2) & 255], body);
  const half = icc.length >> 1;
  const app2 = (seq: number, part: Uint8Array) =>
    segment(0xe2, bytes('ICC_PROFILE\0', [seq, 2], part));
  return bytes(
    [0xff, 0xd8],
    segment(0xe1, bytes('Exif\0\0', new Array(40).fill(7))),
    // Fill bytes before a marker are allowed.
    [0xff, 0xff],
    app2(2, icc.subarray(half)),
    app2(1, icc.subarray(0, half)),
    [0xff, 0xda, 0, 2],
  );
}

const box = (kind: string, ...body: Uint8Array[]) => {
  const inner = bytes(...body);
  return bytes(be32(8 + inner.length), kind, inner);
};
/** An AVIF/HEIF with a `colr` property. */
const heif = (colr: Uint8Array) =>
  bytes(
    box('ftyp', bytes('avif', [0, 0, 0, 0])),
    box(
      'meta',
      bytes([0, 0, 0, 0]),
      box('hdlr', bytes(new Array(20).fill(0))),
      box('iprp', box('ipco', box('ispe', bytes(new Array(12).fill(0))), box('colr', colr))),
    ),
  );

describe('profileIsWide', () => {
  it('tells Display P3 from sRGB by its primaries', () => {
    expect(profileIsWide(profile(P3))).toBe(true);
    expect(profileIsWide(profile(SRGB))).toBe(false);
  });

  it('treats grey, damaged and short profiles as sRGB', () => {
    expect(profileIsWide(profile(P3, 'GRAY'))).toBe(false);
    expect(profileIsWide(profile(P3).subarray(0, 200))).toBe(false);
    expect(profileIsWide(new Uint8Array(10))).toBe(false);
  });
});

describe('isWideGamut', () => {
  it('reads a JPEG profile split across APP2 segments', async () => {
    expect(await isWideGamut(jpeg(profile(P3)))).toBe(true);
    expect(await isWideGamut(jpeg(profile(SRGB)))).toBe(false);
  });

  it("reads a PNG's iCCP, cICP and sRGB", async () => {
    const iccp = async (p: Uint8Array) => pngChunk('iCCP', bytes('P3\0', [0], await deflate(p)));
    expect(await isWideGamut(png(await iccp(profile(P3))))).toBe(true);
    expect(await isWideGamut(png(await iccp(profile(SRGB))))).toBe(false);
    expect(await isWideGamut(png(pngChunk('cICP', [12, 13, 0, 1])))).toBe(true);
    expect(await isWideGamut(png(pngChunk('cICP', [1, 13, 0, 1])))).toBe(false);
    // cICP wins over iCCP; an sRGB chunk means sRGB.
    expect(await isWideGamut(png(pngChunk('cICP', [1, 13, 0, 1]), await iccp(profile(P3))))).toBe(
      false,
    );
    expect(await isWideGamut(png(pngChunk('sRGB', [0])))).toBe(false);
    expect(await isWideGamut(png(pngChunk('sRGB', [0]), await iccp(profile(P3))))).toBe(false);
    expect(await isWideGamut(png(pngChunk('sRGB', [0]), pngChunk('cICP', [12, 13, 0, 1])))).toBe(
      true,
    );
    expect(await isWideGamut(png(pngChunk('iCCP', bytes('x\0', [0], [1, 2, 3]))))).toBe(false);
    // A deflate bomb is cut off, not inflated whole.
    const bomb = await deflate(new Uint8Array(8 * 1024 * 1024));
    expect(await isWideGamut(png(pngChunk('iCCP', bytes('x\0', [0], bomb))))).toBe(false);
  });

  it("reads a WebP's ICCP chunk", async () => {
    const icc = profile(P3);
    const webp = bytes(
      'RIFF',
      le32(0),
      'WEBP',
      'VP8X',
      le32(10),
      new Array(10).fill(0),
      'ICCP',
      le32(icc.length),
      icc,
    );
    expect(await isWideGamut(webp)).toBe(true);
  });

  it("reads an AVIF or HEIF's colr property", async () => {
    expect(await isWideGamut(heif(bytes('nclx', [0, 12, 0, 13, 0, 0, 0x80])))).toBe(true);
    expect(await isWideGamut(heif(bytes('nclx', [0, 1, 0, 13, 0, 0, 0x80])))).toBe(false);
    expect(await isWideGamut(heif(bytes('prof', profile(P3))))).toBe(true);
    // Unspecified primaries say nothing; a profile wins over them.
    const colr = (body: Uint8Array) => box('colr', body);
    const two = bytes(
      box('ftyp', bytes('avif', [0, 0, 0, 0])),
      box(
        'meta',
        bytes([0, 0, 0, 0]),
        box(
          'iprp',
          box(
            'ipco',
            colr(bytes('nclx', [0, 2, 0, 13, 0, 0, 0])),
            colr(bytes('prof', profile(P3))),
          ),
        ),
      ),
    );
    expect(await isWideGamut(two)).toBe(true);
    // The primary item's colr, linked by ipma, not a thumbnail's before it.
    const full = (version: number, flags: number, ...body: (number[] | Uint8Array)[]) =>
      bytes([version, 0, 0, flags], ...body);
    const linked = (primary: number, wide: boolean) =>
      bytes(
        box('ftyp', bytes('heic', [0, 0, 0, 0])),
        box(
          'meta',
          bytes([0, 0, 0, 0]),
          box('pitm', full(0, 0, [0, primary])),
          box(
            'iprp',
            box(
              'ipco',
              colr(bytes('nclx', [0, 1, 0, 13, 0, 0, 0])),
              colr(bytes('prof', profile(P3))),
            ),
            // Item 1 (thumbnail) has property 1; item 2 has property 2, essential.
            box(
              'ipma',
              full(
                0,
                wide ? 1 : 0,
                be32(2),
                wide ? [0, 1, 1, 0, 1, 0, 2, 1, 0x80, 2] : [0, 1, 1, 1, 0, 2, 1, 0x82],
              ),
            ),
          ),
        ),
      );
    expect(await isWideGamut(linked(2, false))).toBe(true);
    expect(await isWideGamut(linked(1, false))).toBe(false);
    expect(await isWideGamut(linked(2, true))).toBe(true);
    expect(await isWideGamut(linked(1, true))).toBe(false);
    // A primary item with no colr of its own (a grid) takes the file's.
    expect(await isWideGamut(linked(3, false))).toBe(true);
    // A 64-bit box size before meta.
    const large = bytes(
      box('ftyp', bytes('avif', [0, 0, 0, 0])),
      be32(1),
      'mdat',
      be32(0),
      be32(24),
      new Array(8).fill(0),
      linked(2, false).subarray(16),
    );
    expect(await isWideGamut(large)).toBe(true);
  });

  it('treats untagged and cut-short files as sRGB', async () => {
    expect(await isWideGamut(png())).toBe(false);
    expect(await isWideGamut(jpeg(profile(P3)).subarray(0, 30))).toBe(false);
    expect(await isWideGamut(new Uint8Array(0))).toBe(false);
  });
});
