/**
 * Whether an image's colours reach past sRGB, from the colour tags it
 * carries: an ICC profile (JPEG APP2, PNG iCCP, WebP ICCP, HEIF/AVIF `colr`)
 * or coded primaries (PNG cICP, HEIF/AVIF `nclx`). Such an image is drawn on
 * a Display P3 canvas, where the browser has one, so its most saturated
 * colours aren't clipped (ADR 0019). Pure functions, worker-safe.
 */

/** How much of the file is read: colour tags come before the image data. */
export const GAMUT_HEAD = 512 * 1024;

/** sRGB's primaries as an ICC profile states them (adapted to D50), in xy. */
const SRGB: Triangle = [
  [0.6484, 0.3309],
  [0.3212, 0.5978],
  [0.1559, 0.066],
];
/** A gamut this much larger than sRGB's counts as wide: Display P3 is 1.36×. */
const WIDER = 1.1;
/** Coded primaries (ITU-T H.273) wider than sRGB: BT.2020, DCI-P3, Display P3. */
const WIDE_PRIMARIES = new Set([9, 11, 12]);

type Point = [number, number];
type Triangle = [Point, Point, Point];

const ascii = (bytes: Uint8Array, at: number, length = 4) =>
  String.fromCharCode(...bytes.subarray(at, at + length));
const u32 = (bytes: Uint8Array, at: number) =>
  new DataView(bytes.buffer, bytes.byteOffset + at, 4).getUint32(0);
const u16 = (bytes: Uint8Array, at: number) => ((bytes[at] ?? 0) << 8) | (bytes[at + 1] ?? 0);

/** Whether the colours of the image starting with `head` are wider than sRGB. */
export async function isWideGamut(head: Uint8Array): Promise<boolean> {
  const tag = colourTag(head);
  if (!tag) return false;
  if (tag.primaries !== undefined) return WIDE_PRIMARIES.has(tag.primaries);
  const profile = tag.deflated ? await inflate(tag.profile) : tag.profile;
  return profile ? profileIsWide(profile) : false;
}

type Tag =
  | { primaries: number; profile?: never }
  | { primaries?: never; profile: Uint8Array; deflated?: boolean };

function colourTag(head: Uint8Array): Tag | undefined {
  try {
    if (head[0] === 0xff && head[1] === 0xd8) return jpegProfile(head);
    if (ascii(head, 1, 3) === 'PNG') return pngTag(head);
    if (ascii(head, 0) === 'RIFF' && ascii(head, 8) === 'WEBP') return webpProfile(head);
    if (ascii(head, 4) === 'ftyp') return heifTag(head);
  } catch {
    // Cut short or damaged: treated as sRGB.
  }
  return undefined;
}

/** JPEG: the ICC profile across its APP2 segments, in order. */
function jpegProfile(jpeg: Uint8Array): Tag | undefined {
  const parts: Uint8Array[] = [];
  let i = 2;
  while (i + 4 <= jpeg.length && jpeg[i] === 0xff) {
    const marker = jpeg[i + 1] as number;
    // Fill bytes before a marker, and markers with no length.
    if (marker === 0xff) {
      i += 1;
      continue;
    }
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) {
      i += 2;
      continue;
    }
    if (marker === 0xda || marker === 0xd9) break; // image data or end
    const length = u16(jpeg, i + 2);
    const body = jpeg.subarray(i + 4, i + 2 + length);
    if (marker === 0xe2 && ascii(body, 0, 12) === 'ICC_PROFILE\0')
      parts[body[12] ?? 0] = body.subarray(14);
    i += 2 + length;
  }
  const chunks = parts.filter(Boolean);
  if (chunks.length === 0) return undefined;
  const profile = new Uint8Array(chunks.reduce((n, c) => n + c.length, 0));
  let at = 0;
  for (const c of chunks) {
    profile.set(c, at);
    at += c.length;
  }
  return { profile };
}

/** PNG: cICP wins over iCCP, as in PNG's third edition; sRGB means sRGB. */
function pngTag(png: Uint8Array): Tag | undefined {
  let profile: Tag | undefined;
  let srgb = false;
  for (let i = 8; i + 8 <= png.length; ) {
    const length = u32(png, i);
    const kind = ascii(png, i + 4);
    const body = png.subarray(i + 8, i + 8 + length);
    if (kind === 'IDAT' || kind === 'IEND') break;
    if (kind === 'cICP') return { primaries: body[0] ?? 1 };
    if (kind === 'sRGB') srgb = true;
    if (kind === 'iCCP' && !profile) {
      const name = body.indexOf(0);
      // Name, its terminator, then the compression method (0: zlib).
      if (name > 0) profile = { profile: body.subarray(name + 2), deflated: true };
    }
    i += 12 + length;
  }
  return srgb ? undefined : profile;
}

/** WebP: the ICCP chunk of an extended file. */
function webpProfile(webp: Uint8Array): Tag | undefined {
  for (let i = 12; i + 8 <= webp.length; ) {
    const length = new DataView(webp.buffer, webp.byteOffset + i + 4, 4).getUint32(0, true);
    if (ascii(webp, i) === 'ICCP') return { profile: webp.subarray(i + 8, i + 8 + length) };
    i += 8 + length + (length % 2);
  }
  return undefined;
}

/** The boxes from `from` to `to`: kind, start of body, end. */
function boxes(file: Uint8Array, from: number, to: number): [string, number, number][] {
  const out: [string, number, number][] = [];
  for (let i = from; i + 8 <= to; ) {
    let size = u32(file, i);
    let header = 8;
    if (size === 1) {
      // A 64-bit size follows the kind (as for a large mdat).
      if (i + 16 > file.length) break;
      size = Number(new DataView(file.buffer, file.byteOffset + i + 8, 8).getBigUint64(0));
      header = 16;
    } else if (size === 0) size = to - i;
    if (size < header) break;
    out.push([ascii(file, i + 4), i + header, Math.min(i + size, to)]);
    i += size;
  }
  return out;
}

/**
 * HEIF and AVIF: the primary item's `colr` properties (pitm and ipma, under
 * meta), or every `colr` in ipco when the file doesn't link them. A profile
 * wins over coded primaries, and "unspecified" primaries (2) say nothing.
 */
function heifTag(file: Uint8Array): Tag | undefined {
  const meta = boxes(file, 0, file.length).find(([kind]) => kind === 'meta');
  if (!meta) return undefined;
  // meta is a full box: version and flags come first.
  const inMeta = boxes(file, meta[1] + 4, meta[2]);
  const pitm = inMeta.find(([kind]) => kind === 'pitm');
  const iprp = inMeta.find(([kind]) => kind === 'iprp');
  if (!iprp) return undefined;
  const inIprp = boxes(file, iprp[1], iprp[2]);
  const ipco = inIprp.find(([kind]) => kind === 'ipco');
  if (!ipco) return undefined;
  const properties = boxes(file, ipco[1], ipco[2]);
  let wanted: Set<number> | undefined;
  const ipma = inIprp.find(([kind]) => kind === 'ipma');
  if (pitm && ipma) {
    const primary = file[pitm[1]] === 0 ? u16(file, pitm[1] + 4) : u32(file, pitm[1] + 4);
    wanted = primaryProperties(file, ipma[1], ipma[2], primary);
  }
  const colours = (only?: Set<number>) => {
    const found: Tag[] = [];
    properties.forEach(([kind, start, end], index) => {
      // ipma counts properties from 1.
      if (kind !== 'colr' || (only && !only.has(index + 1))) return;
      const type = ascii(file, start);
      const primaries = u16(file, start + 4);
      if (type === 'nclx' && primaries !== 2) found.push({ primaries });
      if (type === 'prof' || type === 'rICC')
        found.push({ profile: file.subarray(start + 4, end) });
    });
    return found.find((t) => t.profile) ?? found[0];
  };
  // A primary item with no colour of its own (a grid, whose tiles carry it,
  // as in iPhone photos) takes any in the file.
  return (wanted && colours(wanted)) ?? colours();
}

/** The ipco indices (from 1) that ipma links to item `id`. */
function primaryProperties(file: Uint8Array, start: number, end: number, id: number): Set<number> {
  const version = file[start] ?? 0;
  const wide = ((file[start + 3] ?? 0) & 1) === 1;
  const count = u32(file, start + 4);
  const out = new Set<number>();
  let at = start + 8;
  for (let n = 0; n < count && at < end; n++) {
    const item = version < 1 ? u16(file, at) : u32(file, at);
    at += version < 1 ? 2 : 4;
    const links = file[at] ?? 0;
    at += 1;
    for (let k = 0; k < links; k++) {
      // The top bit marks an essential property; the rest is its index.
      const index = wide ? u16(file, at) & 0x7fff : (file[at] ?? 0) & 0x7f;
      at += wide ? 2 : 1;
      if (item === id) out.add(index);
    }
  }
  return out;
}

/** Whether an RGB matrix profile's primaries span a gamut wider than sRGB's. */
export function profileIsWide(profile: Uint8Array): boolean {
  if (profile.length < 132 || ascii(profile, 16) !== 'RGB ') return false;
  const primaries: Point[] = [];
  const count = u32(profile, 128);
  for (const want of ['rXYZ', 'gXYZ', 'bXYZ']) {
    for (let t = 0; t < count && 132 + 12 * t + 12 <= profile.length; t++) {
      const at = 132 + 12 * t;
      if (ascii(profile, at) !== want) continue;
      const offset = u32(profile, at + 4);
      if (offset + 20 > profile.length || ascii(profile, offset) !== 'XYZ ') return false;
      const view = new DataView(profile.buffer, profile.byteOffset + offset + 8, 12);
      const [x, y, z] = [0, 4, 8].map((k) => view.getInt32(k) / 65536) as [number, number, number];
      const sum = x + y + z;
      if (!(sum > 0)) return false;
      primaries.push([x / sum, y / sum]);
      break;
    }
  }
  // A profile without primaries (a lookup table) is left as sRGB.
  if (primaries.length !== 3) return false;
  return area(primaries as Triangle) > area(SRGB) * WIDER;
}

function area([[ax, ay], [bx, by], [cx, cy]]: Triangle): number {
  return Math.abs((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)) / 2;
}

/** Larger than any real ICC profile: inflating stops past it. */
const MAX_PROFILE = 4 * 1024 * 1024;

/** zlib data inflated by the browser, or undefined when it is damaged or too large. */
async function inflate(data: Uint8Array): Promise<Uint8Array | undefined> {
  try {
    const reader = new Blob([data as Uint8Array<ArrayBuffer>])
      .stream()
      .pipeThrough(new DecompressionStream('deflate'))
      .getReader();
    const parts: Uint8Array[] = [];
    let size = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > MAX_PROFILE) {
        await reader.cancel();
        return undefined;
      }
      parts.push(value);
    }
    const out = new Uint8Array(size);
    let at = 0;
    for (const p of parts) {
      out.set(p, at);
      at += p.length;
    }
    return out;
  } catch {
    return undefined;
  }
}
