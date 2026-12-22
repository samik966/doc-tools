/**
 * Re-encode a PDF picture as JPEG with the browser's own codecs, scaled to a
 * smaller size. Worker-safe: uses createImageBitmap and OffscreenCanvas.
 *
 * Pixels are read as the PDF shows them: no EXIF orientation and no colour
 * conversion from an embedded profile, since PDF viewers apply neither.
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
 * The picture as a `width` × `height` JPEG at `quality` (0–1), or
 * `undefined` when the browser can't read it as the PDF shows it.
 */
export async function pictureToJpeg(
  picture: PicturePixels,
  width: number,
  height: number,
  quality: number,
): Promise<Uint8Array | undefined> {
  const full = await decode(picture);
  if (!full) return undefined;
  let scaled: ImageBitmap | undefined;
  try {
    // A decoder that turned or cropped it doesn't show what the PDF shows.
    if (full.width !== picture.width || full.height !== picture.height) return undefined;
    scaled =
      width === full.width && height === full.height
        ? undefined
        : await createImageBitmap(full, {
            resizeWidth: width,
            resizeHeight: height,
            resizeQuality: 'high',
          });
    const { canvas, context } = canvas2d(width, height);
    context.drawImage(scaled ?? full, 0, 0);
    const blob = await encodeCanvas(canvas, 'jpeg', quality);
    return new Uint8Array(await blob.arrayBuffer());
  } finally {
    scaled?.close();
    full.close();
  }
}

async function decode(picture: PicturePixels): Promise<ImageBitmap | undefined> {
  try {
    if (picture.source === 'jpeg') {
      const jpeg = withoutProfiles(picture.data) as Uint8Array<ArrayBuffer>;
      const blob = new Blob([jpeg], { type: 'image/jpeg' });
      return await createImageBitmap(blob, RAW);
    }
    const rgba = toRgba(picture.data, picture.source === 'gray');
    return await createImageBitmap(new ImageData(rgba, picture.width, picture.height), RAW);
  } catch {
    return undefined;
  }
}

/** Gray or RGB samples → opaque RGBA. */
export function toRgba(samples: Uint8Array, gray: boolean): Uint8ClampedArray<ArrayBuffer> {
  const n = gray ? 1 : 3;
  const pixels = Math.floor(samples.length / n);
  const rgba = new Uint8ClampedArray(pixels * 4);
  for (let i = 0, s = 0, d = 0; i < pixels; i++, s += n, d += 4) {
    const r = samples[s] as number;
    rgba[d] = r;
    rgba[d + 1] = gray ? r : (samples[s + 1] as number);
    rgba[d + 2] = gray ? r : (samples[s + 2] as number);
    rgba[d + 3] = 255;
  }
  return rgba;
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
