/**
 * Decode an image with the browser's own decoders (any format it supports)
 * into zlib-compressed 8-bit samples, ready for a PDF `/FlateDecode` image.
 * Worker-safe: uses createImageBitmap, OffscreenCanvas and CompressionStream.
 */

export interface ImageSamples {
  width: number;
  height: number;
  /** zlib-compressed RGB, 3 bytes per pixel. */
  rgb: Uint8Array;
  /** zlib-compressed alpha, 1 byte per pixel; absent when fully opaque. */
  alpha?: Uint8Array;
}

/** Throws if the browser can't decode the image. EXIF orientation is applied. */
export async function imageSamples(bytes: Uint8Array): Promise<ImageSamples> {
  const bitmap = await createImageBitmap(new Blob([bytes as Uint8Array<ArrayBuffer>]));
  try {
    const { width, height } = bitmap;
    const context = new OffscreenCanvas(width, height).getContext('2d');
    if (!context) throw new Error('2D canvas unavailable');
    context.drawImage(bitmap, 0, 0);
    const { rgb, alpha } = splitChannels(context.getImageData(0, 0, width, height).data);
    return alpha
      ? { width, height, rgb: await deflate(rgb), alpha: await deflate(alpha) }
      : { width, height, rgb: await deflate(rgb) };
  } finally {
    bitmap.close();
  }
}

/** RGBA → RGB plus alpha, or no alpha when every pixel is opaque. */
export function splitChannels(rgba: Uint8ClampedArray | Uint8Array): {
  rgb: Uint8Array;
  alpha?: Uint8Array;
} {
  const pixels = rgba.length / 4;
  const rgb = new Uint8Array(pixels * 3);
  const alpha = new Uint8Array(pixels);
  let opaque = true;
  for (let i = 0; i < pixels; i++) {
    rgb[i * 3] = rgba[i * 4] as number;
    rgb[i * 3 + 1] = rgba[i * 4 + 1] as number;
    rgb[i * 3 + 2] = rgba[i * 4 + 2] as number;
    const a = rgba[i * 4 + 3] as number;
    alpha[i] = a;
    if (a !== 255) opaque = false;
  }
  return opaque ? { rgb } : { rgb, alpha };
}

/** zlib (RFC 1950) compression, as PDF's FlateDecode expects. */
export async function deflate(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([data as Uint8Array<ArrayBuffer>])
    .stream()
    .pipeThrough(new CompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}
