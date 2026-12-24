/**
 * Encode pixels with the browser's own encoders (`OffscreenCanvas.convertToBlob`).
 * Worker-safe.
 */
import { EngineError } from './errors';

export const IMAGE_MIME = { png: 'image/png', jpeg: 'image/jpeg', webp: 'image/webp' } as const;
export type ImageFormat = keyof typeof IMAGE_MIME;

const tooLarge = () => new EngineError('too_large', 'The image is too large for this browser.');

/**
 * A 2D canvas of the given size; throws `too_large` if the browser can't make
 * one. A browser without Display P3 canvases gives an sRGB one instead (or
 * one made again in sRGB, where it rejects the option), encoded untagged as
 * before.
 */
export function canvas2d(
  width: number,
  height: number,
  colorSpace: PredefinedColorSpace = 'srgb',
): { canvas: OffscreenCanvas; context: OffscreenCanvasRenderingContext2D } {
  const make = (space: PredefinedColorSpace) => {
    try {
      const canvas = new OffscreenCanvas(width, height);
      const context = canvas.getContext('2d', { colorSpace: space });
      if (context) return { canvas, context };
    } catch {
      // Too large, or the colour space rejected: tried again or reported below.
    }
    return undefined;
  };
  const made = make(colorSpace) ?? (colorSpace === 'srgb' ? undefined : make('srgb'));
  if (made) return made;
  throw tooLarge();
}

/**
 * Encode a canvas, then release its pixel memory (the canvas is left empty)
 * rather than wait for garbage collection. `quality` (0–1) applies to JPEG and
 * WebP. Throws `unsupported_format` when the browser can't encode the format.
 */
export async function encodeCanvas(
  canvas: OffscreenCanvas,
  format: ImageFormat,
  quality?: number,
): Promise<Blob> {
  const type = IMAGE_MIME[format];
  let blob: Blob;
  try {
    blob = await canvas.convertToBlob(quality === undefined ? { type } : { type, quality });
  } catch {
    throw tooLarge();
  } finally {
    canvas.width = 0;
    canvas.height = 0;
  }
  // Browsers fall back to PNG for a type they can't encode.
  if (blob.type !== type) {
    throw new EngineError(
      'unsupported_format',
      `This browser can't save ${format.toUpperCase()} images. Choose PNG.`,
    );
  }
  return blob;
}
