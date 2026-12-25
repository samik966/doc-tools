/// <reference lib="webworker" />
/**
 * Shape engine worker (ADR 0021): turns stamp text in scripts that need
 * shaping into positioned glyphs, with the bundled fonts it picks for the
 * text (same origin, cached by the browser).
 */
import { concat } from '@/platform/concat';
import { fetchFont } from '@/platform/fonts';
import { loadOnce } from '@/platform/load-once';
import { exposeWorker } from '@/platform/worker-rpc';
import init, * as wasm from './pkg/shape.js';

const load = loadOnce(init);

/** Shaped lines and the fonts (bundled font names) their glyphs come from. */
export interface ShapedText {
  fonts: string[];
  /** Encoded as in `pdf_font::lines`. */
  lines: Uint8Array;
}

const api = {
  async shape(lines: string[], bold: boolean): Promise<ShapedText> {
    await load();
    const text = lines.join('\n');
    const candidates = wasm.fonts_for(text, bold);
    const { data, lengths } = concat(await Promise.all(candidates.map(fetchFont)));
    const shaped = wasm.shape(data, lengths, text);
    try {
      // Only the fonts drawn from: the PDF engine downloads and embeds these.
      const fonts = Array.from(shaped.fonts, (i) => candidates[i] ?? '');
      return { fonts, lines: shaped.lines };
    } finally {
      shaped.free();
    }
  },
};

export type ShapeWorkerApi = typeof api;

exposeWorker(api, { memory: () => load.loaded()?.memory });
