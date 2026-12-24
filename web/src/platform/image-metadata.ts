/**
 * Remove location, camera and other metadata from an image without
 * re-encoding it. Keeps what changes how the image looks: colour profiles,
 * JPEG's Adobe marker (CMYK) and its orientation, rewritten as the only Exif
 * field. Pure functions, worker-safe.
 */
import { concat } from './concat';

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

const ICC = [0x49, 0x43, 0x43, 0x5f, 0x50, 0x52, 0x4f, 0x46, 0x49, 0x4c, 0x45, 0x00]; // ICC_PROFILE\0
const EXIF = [0x45, 0x78, 0x69, 0x66, 0x00, 0x00]; // Exif\0\0

function stripJpeg(jpeg: Uint8Array): Uint8Array | undefined {
  const kept: Uint8Array[] = [jpeg.subarray(0, 2)];
  let orientation = 1;
  let i = 2;
  for (;;) {
    if (i + 3 >= jpeg.length || jpeg[i] !== 0xff) return undefined;
    const marker = jpeg[i + 1] as number;
    if (marker === 0xff) {
      i++; // fill byte
      continue;
    }
    // Image data: the rest is kept as is.
    if (marker === 0xda) {
      if (orientation !== 1) kept.splice(1, 0, exifOrientation(orientation));
      kept.push(jpeg.subarray(i));
      return concat(kept).data;
    }
    const length = ((jpeg[i + 2] as number) << 8) | (jpeg[i + 3] as number);
    const end = i + 2 + length;
    if (length < 2 || end > jpeg.length) return undefined;
    const body = jpeg.subarray(i + 4, end);
    const starts = (id: number[]) => id.every((b, k) => body[k] === b);
    if (marker === 0xe1 && starts(EXIF)) orientation = readOrientation(body.subarray(6));
    // APP0 (JFIF), APP2 when it's a colour profile, APP14 (Adobe) and every
    // non-APP segment stay. Other APPn (Exif, XMP, IPTC, maker data) and
    // comments go.
    const app = marker >= 0xe0 && marker <= 0xef;
    const keep = app
      ? marker === 0xe0 || marker === 0xee || (marker === 0xe2 && starts(ICC))
      : marker !== 0xfe;
    if (keep) kept.push(jpeg.subarray(i, end));
    i = end;
  }
}

/** Exif's orientation (1–8) from its TIFF data, or 1. */
export function readOrientation(tiff: Uint8Array): number {
  const little = tiff[0] === 0x49 && tiff[1] === 0x49;
  if (!little && !(tiff[0] === 0x4d && tiff[1] === 0x4d)) return 1;
  const u16 = (o: number) =>
    little
      ? (tiff[o] ?? 0) | ((tiff[o + 1] ?? 0) << 8)
      : ((tiff[o] ?? 0) << 8) | (tiff[o + 1] ?? 0);
  const u32 = (o: number) => (little ? u16(o) + u16(o + 2) * 65536 : u16(o) * 65536 + u16(o + 2));
  const ifd = u32(4);
  const count = u16(ifd);
  for (let n = 0; n < count; n++) {
    const entry = ifd + 2 + n * 12;
    if (entry + 12 > tiff.length) return 1;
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

/** PNG chunks that hold text, dates or Exif. */
const PNG_METADATA = new Set(['tEXt', 'zTXt', 'iTXt', 'tIME']);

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
    if (!PNG_METADATA.has(type)) kept.push(png.subarray(i, end));
    i = end;
    if (type === 'IEND') return concat(kept).data;
  }
  return undefined;
}

/**
 * A WebP without its XMP and Exif chunks, the orientation kept as the only
 * Exif field. The VP8X flags and the RIFF size follow.
 */
function stripWebp(webp: Uint8Array): Uint8Array | undefined {
  const view = new DataView(webp.buffer, webp.byteOffset, webp.byteLength);
  const kept: Uint8Array[] = [webp.subarray(0, 12)];
  let orientation = 1;
  let vp8x: Uint8Array | undefined;
  let i = 12;
  while (i + 8 <= webp.length) {
    const fourcc = String.fromCharCode(...webp.subarray(i, i + 4));
    const size = view.getUint32(i + 4, true);
    const end = i + 8 + size + (size & 1); // chunks are padded to even
    if (end > webp.length) return undefined;
    if (fourcc === 'EXIF') {
      const data = webp.subarray(i + 8, i + 8 + size);
      // Some writers keep JPEG's "Exif\0\0" before the TIFF data.
      orientation = readOrientation(EXIF.every((b, k) => data[k] === b) ? data.subarray(6) : data);
    } else if (fourcc !== 'XMP ') {
      const chunk = webp.slice(i, end);
      if (fourcc === 'VP8X') vp8x = chunk;
      kept.push(chunk);
    }
    i = end;
  }
  if (i !== webp.length) return undefined;
  if (!vp8x) return webp; // a simple WebP holds no metadata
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
