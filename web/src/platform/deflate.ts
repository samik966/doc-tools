/** zlib (RFC 1950) compression, as PDF's FlateDecode expects. */
export const deflate = (data: Uint8Array) => compress(data, 'deflate');

/** Raw DEFLATE (RFC 1951), as ZIP stores it. */
export const deflateRaw = (data: Uint8Array) => compress(data, 'deflate-raw');

async function compress(data: Uint8Array, format: CompressionFormat): Promise<Uint8Array> {
  const { readable, writable } = new CompressionStream(format);
  const writer = writable.getWriter();
  // Written while the output is read, so backpressure can't stall it.
  const written = writer.write(data as Uint8Array<ArrayBuffer>).then(() => writer.close());
  const chunks: Uint8Array[] = [];
  let size = 0;
  const reader = readable.getReader();
  for (let r = await reader.read(); !r.done; r = await reader.read()) {
    chunks.push(r.value);
    size += r.value.byteLength;
  }
  await written;
  if (chunks.length === 1 && chunks[0]) return chunks[0];
  const out = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}
