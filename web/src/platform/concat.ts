/**
 * Join buffers into one, with each one's length, for a single hand-off to a
 * WASM engine (one copy, made inside the worker).
 */
export function concat(parts: readonly (ArrayBuffer | Uint8Array)[]): {
  data: Uint8Array;
  lengths: Uint32Array;
} {
  const lengths = Uint32Array.from(parts, (p) => p.byteLength);
  const data = new Uint8Array(lengths.reduce((sum, n) => sum + n, 0));
  let offset = 0;
  for (const part of parts) {
    data.set(part instanceof Uint8Array ? part : new Uint8Array(part), offset);
    offset += part.byteLength;
  }
  return { data, lengths };
}
