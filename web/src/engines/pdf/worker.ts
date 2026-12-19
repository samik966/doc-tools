/// <reference lib="webworker" />
/**
 * PDF engine worker: loads the WASM module on first use and runs operations
 * off the main thread. Exposed methods receive transferred ArrayBuffers.
 */
import { exposeWorker } from '@/platform/worker-rpc';
import { zip } from '@/platform/zip';
import { unpack } from './packed';
import init, * as wasm from './pkg/engine.js';

let ready: Promise<unknown> | undefined;
const load = () => (ready ??= init());

/** Join files into one buffer (one copy, inside the worker) for a single hand-off to WASM. */
function concat(files: ArrayBuffer[]): { data: Uint8Array; lengths: Uint32Array } {
  const lengths = Uint32Array.from(files, (f) => f.byteLength);
  const data = new Uint8Array(lengths.reduce((sum, n) => sum + n, 0));
  let offset = 0;
  for (const file of files) {
    data.set(new Uint8Array(file), offset);
    offset += file.byteLength;
  }
  return { data, lengths };
}

/** A split result: the only PDF, or a ZIP of all of them. */
export interface SplitResult {
  data: Uint8Array;
  zipped: boolean;
}

const api = {
  async merge(files: ArrayBuffer[]): Promise<Uint8Array> {
    await load();
    const { data, lengths } = concat(files);
    return wasm.merge(data, lengths);
  },

  async pageCount(file: ArrayBuffer): Promise<number> {
    await load();
    return wasm.page_count(new Uint8Array(file));
  },

  async split(file: ArrayBuffer, groups: number[][], names: string[]): Promise<SplitResult> {
    await load();
    const pdfs = unpack(
      wasm.split(
        new Uint8Array(file),
        Uint32Array.from(groups.flat()),
        Uint32Array.from(groups, (g) => g.length),
      ),
    );
    const [only] = pdfs;
    if (pdfs.length === 1 && only) return { data: only, zipped: false };
    return { data: zip(pdfs.map((data, i) => ({ name: names[i] as string, data }))), zipped: true };
  },

  async rotate(file: ArrayBuffer, turns: number[]): Promise<Uint8Array> {
    await load();
    return wasm.rotate(new Uint8Array(file), Uint8Array.from(turns));
  },
};

export type PdfWorkerApi = typeof api;
exposeWorker(api);
