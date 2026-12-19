/**
 * Reads the engine's packed multi-file result, written by `split` in
 * `engine/wasm/pdf/src/lib.rs`: a little-endian u32 file count, one u32 byte
 * length per file, then the files back to back. Returns views, not copies.
 */
export function unpack(packed: Uint8Array): Uint8Array[] {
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
