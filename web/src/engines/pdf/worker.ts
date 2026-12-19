/// <reference lib="webworker" />
/**
 * PDF engine worker: loads the WASM module on first use and runs operations
 * off the main thread. Exposed methods receive transferred ArrayBuffers.
 */
import { exposeWorker } from '@/platform/worker-rpc';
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

const api = {
  async merge(files: ArrayBuffer[]): Promise<Uint8Array> {
    await load();
    const { data, lengths } = concat(files);
    return wasm.merge(data, lengths);
  },
};

export type PdfWorkerApi = typeof api;
exposeWorker(api);
