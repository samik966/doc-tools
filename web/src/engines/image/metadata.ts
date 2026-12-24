/**
 * Remove location, camera and other metadata from an image without
 * re-encoding it. Keeps what changes how the image looks: colour profiles,
 * JPEG's Adobe marker (CMYK) and its orientation, rewritten as the only Exif
 * field. Pure functions, worker-safe.
 */
import { concat } from '@/platform/concat';

export type ImageKind = 'jpeg' | 'png' | 'webp';

/** The image's format from its first bytes, or undefined for any other. */
export function sniffImage(bytes: Uint8Array): ImageKind | undefined {
  const at = (i: number, ...values: number[]) => values.every((v, k) => bytes[i + k] === v);
  if (at(0, 0xff, 0xd8, 0xff)) return 'jpeg';
  if (at(0, 0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)) return 'png';
  if (at(0, 0x52, 0x49, 0x46, 0x46) && at(8, 0x57, 0x45, 0x42, 0x50)) return 'webp';
  return undefined;
}

/**
 * The image without its metadata, or undefined when that can't be done
 * without changing how it looks (then it has to be re-encoded): a format
 * other than JPEG, PNG or WebP, a damaged file, or a PNG with eXIf (which
 * may turn it).
 */
export function stripMetadata(bytes: Uint8Array): Uint8Array | undefined {
  switch (sniffImage(bytes)) {
    case 'jpeg':
      return stripJpeg(bytes);
    case 'png':
      return stripPng(bytes);
    case 'webp':
      return stripWebp(bytes);
    default:
      return undefined;
  }
}

const JFIF = [0x4a, 0x46, 0x49, 0x46, 0x00]; // JFIF\0
const ICC = [0x49, 0x43, 0x43, 0x5f, 0x50, 0x52, 0x4f, 0x46, 0x49, 0x4c, 0x45, 0x00]; // ICC_PROFILE\0
const EXIF = [0x45, 0x78, 0x69, 0x66, 0x00, 0x00]; // Exif\0\0

/** A standalone JPEG marker, without a length: TEM and RST0–7. */
const standalone = (marker: number) => marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7);

/**
 * The JPEG's segments up to its End of Image without the metadata ones.
 * Anything after EOI goes too: phones append motion-photo video (with its
 * own location), secondary images and maker data there.
 */
function stripJpeg(jpeg: Uint8Array): Uint8Array | undefined {
  const kept: Uint8Array[] = [jpeg.subarray(0, 2)];
  let orientation = 1;
  let i = 2;
  for (;;) {
    if (i + 1 >= jpeg.length || jpeg[i] !== 0xff) return undefined;
    const marker = jpeg[i + 1] as number;
    if (marker === 0xff) {
      i++; // fill byte
      continue;
    }
    if (marker === 0xd9) {
      kept.push(jpeg.subarray(i, i + 2));
      // JFIF's APP0 has to come first.
      if (orientation !== 1)
        kept.splice(kept[1]?.[1] === 0xe0 ? 2 : 1, 0, exifOrientation(orientation));
      return concat(kept).data;
    }
    if (standalone(marker)) {
      kept.push(jpeg.subarray(i, i + 2));
      i += 2;
      continue;
    }
    if (i + 3 >= jpeg.length) return undefined;
    const length = ((jpeg[i + 2] as number) << 8) | (jpeg[i + 3] as number);
    let end = i + 2 + length;
    if (length < 2 || end > jpeg.length) return undefined;
    if (marker === 0xda) {
      // A scan: its header, then image data up to the next marker. In the
      // data 0xFF is followed by 0x00 (a stuffed byte), a restart marker or
      // another 0xFF (fill).
      while (end + 1 < jpeg.length) {
        const next = jpeg[end + 1] as number;
        if (jpeg[end] === 0xff && next !== 0x00 && next !== 0xff && !standalone(next)) break;
        end++;
      }
      if (end + 1 >= jpeg.length) return undefined; // no End of Image
      kept.push(jpeg.subarray(i, end));
      i = end;
      continue;
    }
    const body = jpeg.subarray(i + 4, end);
    const starts = (id: number[]) => id.every((b, k) => body[k] === b);
    if (marker === 0xe1 && starts(EXIF)) orientation = readOrientation(body.subarray(6));
    // JFIF's APP0, APP2 when it's a colour profile, APP14 (Adobe) and every
    // non-APP segment stay. Other APPn (Exif, XMP, IPTC, maker data, JFXX
    // thumbnails) and comments go.
    const app = marker >= 0xe0 && marker <= 0xef;
    const keep = app
      ? (marker === 0xe0 && starts(JFIF)) || marker === 0xee || (marker === 0xe2 && starts(ICC))
      : marker !== 0xfe;
    if (keep) kept.push(jpeg.subarray(i, end));
    i = end;
  }
}

/** Exif's orientation (1–8) from its TIFF data, or 1. */
export function readOrientation(tiff: Uint8Array): number {
  return orientationIn(tiff) ?? 1;
}

/** Exif's orientation, 1 when it has none, or undefined when its IFD0 is cut off. */
function orientationIn(tiff: Uint8Array): number | undefined {
  const little = tiff[0] === 0x49 && tiff[1] === 0x49;
  if (!little && !(tiff[0] === 0x4d && tiff[1] === 0x4d)) return 1;
  const u16 = (o: number) =>
    little
      ? (tiff[o] ?? 0) | ((tiff[o + 1] ?? 0) << 8)
      : ((tiff[o] ?? 0) << 8) | (tiff[o + 1] ?? 0);
  const u32 = (o: number) => (little ? u16(o) + u16(o + 2) * 65536 : u16(o) * 65536 + u16(o + 2));
  const ifd = u32(4);
  if (ifd + 2 > tiff.length) return undefined;
  const count = u16(ifd);
  for (let n = 0; n < count; n++) {
    const entry = ifd + 2 + n * 12;
    if (entry + 12 > tiff.length) return undefined;
    if (u16(entry) === 0x0112) {
      const value = u16(entry + 8);
      return value >= 1 && value <= 8 ? value : 1;
    }
  }
  return 1;
}

/** Big-endian TIFF data whose IFD0 holds only the orientation. */
// biome-ignore format: byte layout
const tiffOrientation = (value: number) => [
  0x4d, 0x4d, 0x00, 0x2a, 0x00, 0x00, 0x00, 0x08, // header, IFD0 at 8
  0x00, 0x01, // one entry
  0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, value, 0x00, 0x00, // Orientation, SHORT
  0x00, 0x00, 0x00, 0x00, // no next IFD
];

/** An APP1 segment whose Exif holds only the orientation. */
function exifOrientation(value: number): Uint8Array {
  return new Uint8Array([0xff, 0xe1, 0x00, 34, ...EXIF, ...tiffOrientation(value)]);
}

/**
 * PNG chunks that change how the image looks, or animate it; the rest
 * (text, dates, provenance, private chunks) goes.
 */
const PNG_KEEP = new Set([
  'IHDR',
  'PLTE',
  'IDAT',
  'IEND',
  'tRNS',
  'gAMA',
  'cHRM',
  'sRGB',
  'iCCP',
  'sBIT',
  'cICP',
  'mDCV',
  'cLLI',
  'bKGD',
  'pHYs',
  'acTL',
  'fcTL',
  'fdAT',
]);

function stripPng(png: Uint8Array): Uint8Array | undefined {
  const kept: Uint8Array[] = [png.subarray(0, 8)];
  let i = 8;
  while (i + 12 <= png.length) {
    const length = new DataView(png.buffer, png.byteOffset + i).getUint32(0);
    const type = String.fromCharCode(...png.subarray(i + 4, i + 8));
    const end = i + 12 + length;
    if (end > png.length) return undefined;
    // eXIf may turn the image: dropping it would change how it looks.
    if (type === 'eXIf') return undefined;
    if (PNG_KEEP.has(type)) kept.push(png.subarray(i, end));
    i = end;
    if (type === 'IEND') return concat(kept).data;
  }
  return undefined;
}

/**
 * A WebP without its XMP and Exif chunks, the orientation kept as the only
 * Exif field. The VP8X flags and the RIFF size follow.
 */
/** WebP chunks that hold the image, its colour profile or its animation. */
const WEBP_KEEP = new Set(['VP8 ', 'VP8L', 'ALPH', 'ICCP', 'ANIM', 'ANMF']);

function stripWebp(webp: Uint8Array): Uint8Array | undefined {
  const view = new DataView(webp.buffer, webp.byteOffset, webp.byteLength);
  const riffEnd = 8 + view.getUint32(4, true);
  if (riffEnd > webp.length) return undefined;
  const kept: Uint8Array[] = [webp.subarray(0, 12)];
  let orientation = 1;
  let metadata = false;
  let vp8x: Uint8Array | undefined;
  let i = 12;
  while (i + 8 <= riffEnd) {
    const fourcc = String.fromCharCode(...webp.subarray(i, i + 4));
    const size = view.getUint32(i + 4, true);
    const end = i + 8 + size + (size & 1); // chunks are padded to even
    if (end > riffEnd) return undefined;
    if (fourcc === 'EXIF') {
      metadata = true;
      const data = webp.subarray(i + 8, i + 8 + size);
      // Some writers keep JPEG's "Exif\0\0" before the TIFF data.
      orientation = readOrientation(EXIF.every((b, k) => data[k] === b) ? data.subarray(6) : data);
    } else if (fourcc === 'VP8X') {
      vp8x = webp.slice(i, end); // its flags change
      kept.push(vp8x);
    } else if (WEBP_KEEP.has(fourcc)) {
      kept.push(webp.subarray(i, end));
    } else {
      metadata = true; // XMP, provenance, private chunks
    }
    i = end;
  }
  if (i !== riffEnd) return undefined;
  // A simple WebP holds no metadata; one with metadata but no VP8X is broken.
  if (!vp8x) return metadata ? undefined : webp.subarray(0, riffEnd);
  // Exif 0x08, XMP 0x04.
  vp8x[8] = ((vp8x[8] as number) & ~0x0c) | (orientation !== 1 ? 0x08 : 0);
  if (orientation !== 1) {
    const tiff = tiffOrientation(orientation);
    kept.push(new Uint8Array([0x45, 0x58, 0x49, 0x46, tiff.length, 0, 0, 0, ...tiff])); // EXIF
  }
  const out = concat(kept).data;
  new DataView(out.buffer).setUint32(4, out.length - 8, true);
  return out;
}

/**
 * Whether a WebP or PNG is animated, from its first bytes: the VP8X
 * animation flag, or an acTL chunk ahead of the image data. Undefined when
 * a PNG's chunks before its image data run past them.
 */
export function isAnimated(head: Uint8Array): boolean | undefined {
  const kind = sniffImage(head);
  if (kind === 'webp')
    return (
      String.fromCharCode(...head.subarray(12, 16)) === 'VP8X' && ((head[20] ?? 0) & 0x02) !== 0
    );
  if (kind !== 'png') return false;
  const view = new DataView(head.buffer, head.byteOffset, head.byteLength);
  for (let i = 8; i + 8 <= head.length; ) {
    const type = String.fromCharCode(...head.subarray(i + 4, i + 8));
    if (type === 'acTL') return true;
    if (type === 'IDAT') return false;
    i += 12 + view.getUint32(i);
  }
  return undefined;
}

/**
 * Whether an image may be stored turned (an orientation other than 1), from
 * its first bytes. True when it can't tell: a JPEG whose Exif is past
 * them, or a format other than JPEG, PNG or WebP.
 */
export function mayBeTurned(head: Uint8Array): boolean {
  switch (sniffImage(head)) {
    case 'jpeg': {
      for (let i = 2; i + 4 <= head.length; ) {
        if (head[i] !== 0xff) return true;
        const marker = head[i + 1] as number;
        if (marker === 0xda || marker === 0xd9) return false;
        const end = i + 2 + (((head[i + 2] as number) << 8) | (head[i + 3] as number));
        const body = head.subarray(i + 4, end);
        // Phones' Exif runs past the first bytes (it holds a thumbnail),
        // but IFD0, with the orientation, comes first.
        if (marker === 0xe1 && EXIF.every((b, k) => body[k] === b)) {
          return orientationIn(body.subarray(6)) !== 1;
        }
        i = end;
      }
      return true;
    }
    case 'png': {
      const view = new DataView(head.buffer, head.byteOffset, head.byteLength);
      for (let i = 8; i + 8 <= head.length; ) {
        const type = String.fromCharCode(...head.subarray(i + 4, i + 8));
        if (type === 'eXIf') return true;
        if (type === 'IDAT') return false;
        i += 12 + view.getUint32(i);
      }
      return true;
    }
    case 'webp':
      // Exif, where the orientation would be, flagged in VP8X.
      return (
        String.fromCharCode(...head.subarray(12, 16)) === 'VP8X' && ((head[20] ?? 0) & 0x08) !== 0
      );
    default:
      return true;
  }
}
