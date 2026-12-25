/// <reference lib="webworker" />
/**
 * Shape engine worker (ADRs 0021, 0022): turns stamp text in scripts that
 * need shaping into positioned glyphs, with the bundled fonts it picks for
 * the text (same origin, cached by the browser).
 */

import { fontBuilt } from '@/platform/cjk-slices';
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
    // A CJK slice with no characters isn't built: the text's characters
    // in it are reported as ones the fonts can't show.
    const candidates = wasm.fonts_for(text, bold).filter(fontBuilt);
    const { data, lengths } = concat(await Promise.all(candidates.map(fetchFont)));
    // The browser's language picks the regional forms of Chinese characters.
    const shaped = wasm.shape(data, lengths, text, navigator.language);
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
