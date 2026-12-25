/**
 * Public API of the shape engine (ADR 0021). Features import only this file.
 * The worker and its WASM module load on the first call: only for text in
 * scripts that need shaping (the PDF engine's `needsShaping`).
 */

import { type CallOptions, createWorkerClient } from '@/platform/worker-rpc';
import type { ShapedText, ShapeWorkerApi } from './worker';

export type { ShapedText };

const client = createWorkerClient<ShapeWorkerApi>(
  () =>
    new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'shape-engine' }),
  { idleMs: 60_000 },
);

/**
 * Shape each string as one line, regular or bold, for the PDF engine's
 * stamps. Throws `unsupported_text` for a character no bundled font has.
 */
export function shape(lines: string[], bold: boolean, call?: CallOptions): Promise<ShapedText> {
  return client.call('shape', [lines, bold], [], call);
}
