/**
 * Re-encode a PDF picture as JPEG with the browser's own codecs, scaled to a
 * smaller size. Worker-safe: uses createImageBitmap and OffscreenCanvas.
 *
 * Pixels are read as the PDF shows them: no EXIF orientation and no colour
 * conversion from an embedded profile, since PDF viewers apply neither.
 *
 * Where the browser has `ImageDecoder`, a JPEG is decoded at the smallest
 * scale its format offers (eighths of the full size) that still covers the
 * target: about half the time of a full decode, and less memory.
 */
import { canvas2d, encodeCanvas } from '@/platform/image-encode';

/** How the picture's pixels are given: a JPEG, or 8-bit samples. */
export type PictureSource = 'jpeg' | 'gray' | 'rgb';

export interface PicturePixels {
  data: Uint8Array;
  source: PictureSource;
  width: number;
  height: number;
}

const RAW: ImageBitmapOptions = { colorSpaceConversion: 'none', premultiplyAlpha: 'none' };

/**
 * The picture as a `width` × `height` JPEG at `quality` (0–1), in gray if
 * asked, or `undefined` when the browser can't read it as the PDF shows it.
 * `decoloured`: gray was asked for and the picture had colour.
 */
export async function pictureToJpeg(
  picture: PicturePixels,
  width: number,
  height: number,
  quality: number,
  gray = false,
): Promise<{ jpeg: Uint8Array; decoloured: boolean } | undefined> {
  const jpeg = picture.source === 'jpeg' && withoutProfiles(picture.data);
  const reduced = jpeg && (await decodeReduced(jpeg, picture, width, height));
  const full = reduced || (await decode(picture));
  if (!full) return undefined;
  let scaled: ImageBitmap | undefined;
  try {
    const [w, h] = reduced
      ? [reduced.displayWidth, reduced.displayHeight]
      : [(full as ImageBitmap).width, (full as ImageBitmap).height];
    // A decoder that turned or cropped it doesn't show what the PDF shows.
    if (!reduced && (w !== picture.width || h !== picture.height)) return undefined;
    scaled =
      width === w && height === h
        ? undefined
        : await createImageBitmap(full, {
            resizeWidth: width,
            resizeHeight: height,
            resizeQuality: 'high',
          });
    const { canvas, context } = canvas2d(width, height);
    context.drawImage(scaled ?? full, 0, 0);
    let decoloured = false;
    // Gray samples are gray already.
    if (gray && picture.source !== 'gray') {
      const image = context.getImageData(0, 0, width, height);
      decoloured = toGray(image.data);
      context.putImageData(image, 0, 0);
    }
    const blob = await encodeCanvas(canvas, 'jpeg', quality);
    return { jpeg: new Uint8Array(await blob.arrayBuffer()), decoloured };
  } finally {
    scaled?.close();
    full.close();
  }
}

/** The scale, in eighths, that a JPEG decoder can reach and that covers the target. */
export function eighths(full: number, target: number): number {
  return Math.min(8, Math.max(1, Math.ceil((8 * target) / full)));
}

/**
 * The JPEG decoded at a reduced scale that covers `width` × `height`, or
 * `undefined` when `ImageDecoder` is missing, fails, or returns a size that
 * isn't that scale of the picture (then the full decode is used).
 */
async function decodeReduced(
  jpeg: Uint8Array,
  picture: PicturePixels,
  width: number,
  height: number,
): Promise<VideoFrame | undefined> {
  if (typeof ImageDecoder === 'undefined') return undefined;
  const k = Math.max(eighths(picture.width, width), eighths(picture.height, height));
  if (k === 8) return undefined;
  const desiredWidth = Math.ceil((picture.width * k) / 8);
  const desiredHeight = Math.ceil((picture.height * k) / 8);
  let decoder: ImageDecoder | undefined;
  let frame: VideoFrame | undefined;
  try {
    decoder = new ImageDecoder({
      data: jpeg as Uint8Array<ArrayBuffer>,
      type: 'image/jpeg',
      colorSpaceConversion: 'none',
      desiredWidth,
      desiredHeight,
    });
    frame = (await decoder.decode()).image;
    const w = frame.displayWidth;
    const h = frame.displayHeight;
    // Decoders round an eighth either way; one that ignores the request gives
    // the full size. Anything else was turned or cropped.
    const scaled =
      w >= width &&
      h >= height &&
      Math.abs(w - desiredWidth) <= 1 &&
      Math.abs(h - desiredHeight) <= 1;
    const fits = scaled || (w === picture.width && h === picture.height);
    if (fits) return frame;
    frame.close();
    return undefined;
  } catch {
    frame?.close();
    return undefined;
  } finally {
    decoder?.close();
  }
}

async function decode(picture: PicturePixels): Promise<ImageBitmap | undefined> {
  try {
    if (picture.source === 'jpeg') {
      // Profiles are already neutralised by `pictureToJpeg`.
      const blob = new Blob([picture.data as Uint8Array<ArrayBuffer>], { type: 'image/jpeg' });
      return await createImageBitmap(blob, RAW);
    }
    const rgba = toRgba(picture.data, picture.source === 'gray');
    return await createImageBitmap(new ImageData(rgba, picture.width, picture.height), RAW);
  } catch {
    return undefined;
  }
}

/**
 * Gray or RGB samples → opaque RGBA, one 32-bit word per pixel. The words
 * are little-endian, as on every platform browsers run on.
 */
export function toRgba(samples: Uint8Array, gray: boolean): Uint8ClampedArray<ArrayBuffer> {
  const pixels = gray ? samples.length : Math.floor(samples.length / 3);
  const words = new Uint32Array(pixels);
  if (gray) {
    for (let i = 0; i < pixels; i++) words[i] = 0xff000000 | ((samples[i] as number) * 0x010101);
  } else {
    for (let i = 0, s = 0; i < pixels; i++, s += 3) {
      words[i] =
        (0xff000000 |
          ((samples[s + 2] as number) << 16) |
          ((samples[s + 1] as number) << 8) |
          (samples[s] as number)) >>>
        0;
    }
  }
  return new Uint8ClampedArray(words.buffer);
}

/** Channels further apart than this anywhere count as colour, past JPEG's rounding. */
const COLOUR = 4;

/**
 * RGBA pixels to gray in place, by Rec. 601 luma, the weights JPEG's own
 * YCbCr uses: the encoder then keeps the same brightness and no colour.
 * Done on the pixels, not with a canvas `filter`, which not every browser's
 * OffscreenCanvas supports. Returns whether any pixel had colour.
 */
export function toGray(rgba: Uint8ClampedArray): boolean {
  let colour = false;
  for (let i = 0; i < rgba.length; i += 4) {
    const r = rgba[i] as number;
    const g = rgba[i + 1] as number;
    const b = rgba[i + 2] as number;
    if (!colour && Math.max(r, g, b) - Math.min(r, g, b) > COLOUR) colour = true;
    const y = (19595 * r + 38470 * g + 7471 * b + 32768) >> 16;
    rgba[i] = y;
    rgba[i + 1] = y;
    rgba[i + 2] = y;
  }
  return colour;
}

/** APP1 "Exif\0" and APP2 "ICC_PROFILE\0" segments: marker, then identifier. */
const IGNORED: readonly (readonly number[])[] = [
  [0xe1, 0x45, 0x78, 0x69, 0x66, 0x00],
  [0xe2, 0x49, 0x43, 0x43, 0x5f, 0x50, 0x52, 0x4f, 0x46, 0x49, 0x4c, 0x45, 0x00],
];

/**
 * The JPEG with its Exif and ICC profile segments turned into APP15
 * segments, which decoders skip: no browser then applies an EXIF orientation
 * or converts from the embedded profile, whatever its `createImageBitmap`
 * options support. Changes `jpeg` in place.
 */
export function withoutProfiles(jpeg: Uint8Array): Uint8Array {
  let i = 2; // past SOI
  while (i + 3 < jpeg.length && jpeg[i] === 0xff) {
    const marker = jpeg[i + 1] as number;
    if (marker === 0xff) {
      i++; // fill byte
      continue;
    }
    if (marker === 0xda || marker === 0xd9) break; // image data or end
    const length = ((jpeg[i + 2] as number) << 8) | (jpeg[i + 3] as number);
    const at = i;
    const ignored = IGNORED.some(
      ([m, ...id]) => marker === m && id.every((b, k) => jpeg[at + 4 + k] === b),
    );
    if (ignored) jpeg[i + 1] = 0xef;
    i += 2 + length;
  }
  return jpeg;
}
