/// <reference lib="webworker" />
/**
 * PDF engine worker: loads the WASM module on first use and runs operations
 * off the main thread. Exposed methods receive transferred ArrayBuffers.
 */
import { exposeWorker } from '@/platform/worker-rpc';
import { zip } from '@/platform/zip';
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

  async pageCount(file: ArrayBuffer): Promise<number> {
    await load();
    return wasm.page_count(new Uint8Array(file));
  },

  async split(file: ArrayBuffer, groups: number[][], names: string[]): Promise<Uint8Array> {
    await load();
    const packed = wasm.split(
      new Uint8Array(file),
      Uint32Array.from(groups.flat()),
      Uint32Array.from(groups, (g) => g.length),
    );
    const pdfs = unpack(packed);
    if (pdfs.length === 1 && pdfs[0]) return pdfs[0];
    return zip(pdfs.map((data, i) => ({ name: names[i] ?? `part-${i + 1}.pdf`, data })));
  },

  async rotate(file: ArrayBuffer, turns: number[]): Promise<Uint8Array> {
    await load();
    return wasm.rotate(new Uint8Array(file), Uint8Array.from(turns));
  },
};

/** Views into the engine's packed result: u32 count, u32 lengths, then the files. */
function unpack(packed: Uint8Array): Uint8Array[] {
  const view = new DataView(packed.buffer, packed.byteOffset, packed.byteLength);
  const count = view.getUint32(0, true);
  let offset = 4 * (count + 1);
  return Array.from({ length: count }, (_, i) => {
    const length = view.getUint32(4 * (i + 1), true);
    const file = packed.subarray(offset, offset + length);
    offset += length;
    return file;
  });
}

export type PdfWorkerApi = typeof api;
exposeWorker(api);
