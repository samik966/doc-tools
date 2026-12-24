/** Bytes read from the start of an image to find its size; JPEG metadata comes first. */
const HEAD = 512 * 1024;

/**
 * Width and height from an image's header, without decoding it: PNG, JPEG,
 * GIF, WebP and BMP. `undefined` for other formats (HEIC, AVIF, …) or a
 * header that can't be read; the decoder then has the last word.
 */
export async function imageSize(file: Blob): Promise<[number, number] | undefined> {
  const view = new DataView(await file.slice(0, HEAD).arrayBuffer());
  return sizeFromHeader(view);
}

export function sizeFromHeader(v: DataView): [number, number] | undefined {
  const n = v.byteLength;
  const u8 = (at: number) => (at < n ? v.getUint8(at) : -1);
  const ascii = (at: number, text: string) =>
    [...text].every((c, i) => u8(at + i) === c.charCodeAt(0));
  const u16 = (at: number, little = false) => (at + 2 <= n ? v.getUint16(at, little) : 0);
  const u32 = (at: number, little = false) => (at + 4 <= n ? v.getUint32(at, little) : 0);
  const i32 = (at: number) => (at + 4 <= n ? v.getInt32(at, true) : 0);
  const ok = (w: number, h: number): [number, number] | undefined =>
    w > 0 && h > 0 ? [w, h] : undefined;

  // PNG: signature, then IHDR.
  if (u32(0) === 0x89504e47 && ascii(12, 'IHDR')) return ok(u32(16), u32(20));
  // GIF: logical screen size.
  if (ascii(0, 'GIF8')) return ok(u16(6, true), u16(8, true));
  // BMP: BITMAPINFOHEADER; a negative height means top-down rows.
  if (ascii(0, 'BM') && u32(14, true) >= 40) {
    return ok(Math.abs(i32(18)), Math.abs(i32(22)));
  }
  // WebP: lossy, lossless or extended.
  if (ascii(0, 'RIFF') && ascii(8, 'WEBP')) {
    if (ascii(12, 'VP8 ')) return ok(u16(26, true) & 0x3fff, u16(28, true) & 0x3fff);
    if (ascii(12, 'VP8L') && u8(20) === 0x2f) {
      const bits = u32(21, true);
      return ok((bits & 0x3fff) + 1, ((bits >>> 14) & 0x3fff) + 1);
    }
    if (ascii(12, 'VP8X')) {
      const w = u8(24) | (u8(25) << 8) | (u8(26) << 16);
      const h = u8(27) | (u8(28) << 8) | (u8(29) << 16);
      return ok(w + 1, h + 1);
    }
    return undefined;
  }
  // JPEG: walk the segments to the first start-of-frame.
  if (u16(0) === 0xffd8) {
    let at = 2;
    while (at + 9 <= n) {
      if (u8(at) !== 0xff) return undefined;
      const marker = u8(at + 1);
      if (marker === 0xff) {
        at += 1; // fill byte
        continue;
      }
      // SOF0–SOF15, except DHT (C4), JPG (C8) and DAC (CC).
      if (marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker)) {
        return ok(u16(at + 7), u16(at + 5));
      }
      at += 2 + u16(at + 2);
    }
  }
  return undefined;
}
