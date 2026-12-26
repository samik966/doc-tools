/**
 * Minimal ZIP writer (APPNOTE 6.3.x): entries are stored uncompressed, which
 * suits PDFs (already compressed) and keeps this tiny, or deflated by the
 * browser for text such as a Word document's XML. Without ZIP64, an archive
 * holds at most 65,535 entries and 4 GiB.
 */
import { deflateRaw } from './deflate';
import { EngineError } from './errors';

export interface ZipEntry {
  name: string;
  data: Uint8Array;
  /** Stored as is by `zipDeflated`, for data already compressed (JPEG). */
  store?: boolean;
}

/** An entry deflated already (`deflatePieces`): its raw DEFLATE data, size and CRC-32. */
export interface DeflatedEntry {
  name: string;
  packed: Uint8Array;
  size: number;
  crc: number;
}

/** An entry whose data stays in a Blob (e.g. from `convertToBlob`). */
export interface BlobZipEntry {
  name: string;
  data: Blob;
}

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

/**
 * CRC-32 (IEEE 802.3), as ZIP requires. Given the CRC of the data before,
 * that of the two together: data can be checked a piece at a time.
 */
export function crc32(data: Uint8Array, before = 0): number {
  let crc = (before ^ 0xffffffff) >>> 0;
  // Indexed: several times faster than for…of on large buffers.
  for (let i = 0; i < data.length; i++) {
    crc = (CRC_TABLE[(crc ^ (data[i] as number)) & 0xff] as number) ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

/** MS-DOS date and time fields; ZIP can't represent years before 1980. */
function dosDateTime(date: Date): [time: number, day: number] {
  const year = Math.max(1980, date.getFullYear());
  return [
    (date.getHours() << 11) | (date.getMinutes() << 5) | (date.getSeconds() >> 1),
    ((year - 1980) << 9) | ((date.getMonth() + 1) << 5) | date.getDate(),
  ];
}

interface Member {
  name: string;
  size: number;
  crc: number;
  /** Bytes in the archive, when deflated (method 8); stored otherwise. */
  packed?: number;
}

/**
 * Each member's local header, and the central directory with the end
 * record, for members laid out as header, data, header, data, …
 */
function layout(members: Member[], date: Date): { headers: Uint8Array[]; central: Uint8Array } {
  const encoder = new TextEncoder();
  const [time, day] = dosDateTime(date);
  const files = members.map((m) => ({ ...m, nameBytes: encoder.encode(m.name) }));
  const localSize = files.reduce((n, f) => n + 30 + f.nameBytes.length + (f.packed ?? f.size), 0);
  const centralSize = files.reduce((n, f) => n + 46 + f.nameBytes.length, 0);
  if (files.length > 0xffff) {
    throw new EngineError(
      'too_many_files',
      'That would make more than 65,535 files. Put more pages in each file.',
    );
  }
  // Without ZIP64, a member's size, like the archive's, fits in 32 bits.
  if (localSize + centralSize + 22 > 0xffffffff || files.some((f) => f.size > 0xffffffff)) {
    throw new EngineError(
      'too_large',
      'The files add up to more than 4 GB, the most a ZIP file can hold.',
    );
  }
  const writer = (length: number) => {
    const out = new Uint8Array(length);
    const view = new DataView(out.buffer);
    let pos = 0;
    return {
      out,
      u16(v: number) {
        view.setUint16(pos, v, true);
        pos += 2;
      },
      u32(v: number) {
        view.setUint32(pos, v, true);
        pos += 4;
      },
      bytes(b: Uint8Array) {
        out.set(b, pos);
        pos += b.length;
      },
    };
  };
  // version needed 2.0, flag bit 11 = UTF-8 names, method 0 = stored or 8 = deflated
  const common = (w: ReturnType<typeof writer>, f: (typeof files)[number]) => {
    w.u16(20);
    w.u16(0x0800);
    w.u16(f.packed === undefined ? 0 : 8);
    w.u16(time);
    w.u16(day);
    w.u32(f.crc);
    w.u32(f.packed ?? f.size);
    w.u32(f.size);
    w.u16(f.nameBytes.length);
    w.u16(0);
  };

  const offsets: number[] = [];
  let offset = 0;
  const headers = files.map((f) => {
    const w = writer(30 + f.nameBytes.length);
    w.u32(0x04034b50);
    common(w, f);
    w.bytes(f.nameBytes);
    offsets.push(offset);
    offset += w.out.length + (f.packed ?? f.size);
    return w.out;
  });
  const w = writer(centralSize + 22);
  files.forEach((f, i) => {
    w.u32(0x02014b50);
    w.u16(20); // version made by
    common(w, f);
    w.u16(0); // comment length
    w.u16(0); // disk number
    w.u16(0); // internal attributes
    w.u32(0); // external attributes
    w.u32(offsets[i] as number);
    w.bytes(f.nameBytes);
  });
  w.u32(0x06054b50);
  w.u16(0);
  w.u16(0);
  w.u16(files.length);
  w.u16(files.length);
  w.u32(centralSize);
  w.u32(offset);
  w.u16(0);
  return { headers, central: w.out };
}

/** Members and their bytes in the archive, laid out in one buffer. */
function write(members: Member[], data: Uint8Array[], date: Date): Uint8Array {
  const { headers, central } = layout(members, date);
  const size = headers.reduce((n, h, i) => n + h.length + (data[i]?.length ?? 0), 0);
  const out = new Uint8Array(size + central.length);
  let pos = 0;
  headers.forEach((header, i) => {
    out.set(header, pos);
    pos += header.length;
    const bytes = data[i] ?? new Uint8Array();
    out.set(bytes, pos);
    pos += bytes.length;
  });
  out.set(central, pos);
  return out;
}

/** Build a ZIP archive in memory. Names are stored as UTF-8. */
export function zip(entries: ZipEntry[], date = new Date()): Uint8Array {
  const members = entries.map((e) => ({ name: e.name, size: e.data.length, crc: crc32(e.data) }));
  return write(
    members,
    entries.map((e) => e.data),
    date,
  );
}

/**
 * Build a ZIP archive in memory with every entry deflated, but those to
 * `store`; entries deflated already (`deflatePieces`) are written as they are.
 */
export async function zipDeflated(
  entries: (ZipEntry | DeflatedEntry)[],
  date = new Date(),
): Promise<Uint8Array> {
  const packed = await Promise.all(
    entries.map((e) =>
      'packed' in e ? e.packed : e.store ? Promise.resolve(e.data) : deflateRaw(e.data),
    ),
  );
  const members = entries.map(
    (e, i): Member =>
      'packed' in e
        ? { name: e.name, size: e.size, crc: e.crc, packed: e.packed.length }
        : {
            name: e.name,
            size: e.data.length,
            crc: crc32(e.data),
            ...(e.store ? {} : { packed: packed[i]?.length ?? 0 }),
          },
  );
  return write(members, packed, date);
}

/**
 * Deflate data given a piece at a time by `next` (empty once there is no
 * more), for a ZIP entry: only the compressed data is held, and each piece
 * is asked for once the compressor has taken the one before.
 */
export async function deflatePieces(name: string, next: () => Uint8Array): Promise<DeflatedEntry> {
  const { readable, writable } = new CompressionStream('deflate-raw');
  const writer = writable.getWriter();
  let size = 0;
  let crc = 0;
  const written = (async () => {
    for (let piece = next(); piece.length > 0; piece = next()) {
      size += piece.length;
      crc = crc32(piece, crc);
      await writer.ready;
      // Its failure shows in the next `ready` or in `close`.
      writer.write(piece as Uint8Array<ArrayBuffer>).catch(() => {});
    }
    await writer.close();
  })();
  // Read while written, so backpressure can't stall it. A failure to write
  // (the engine's, say) ends the reading, and is the one given.
  written.catch((error: unknown) => writer.abort(error).catch(() => {}));
  let packed: Uint8Array;
  try {
    packed = new Uint8Array(await new Response(readable).arrayBuffer());
  } catch (error) {
    await written;
    throw error;
  }
  await written;
  return { name, packed, size, crc };
}

/**
 * Build a ZIP archive as a Blob that refers to the entries' Blobs instead of
 * copying them. Each entry is read once, for its checksum.
 */
export async function zipBlobs(entries: BlobZipEntry[], date = new Date()): Promise<Blob> {
  const members: Member[] = [];
  for (const e of entries) {
    members.push({
      name: e.name,
      size: e.data.size,
      crc: crc32(new Uint8Array(await e.data.arrayBuffer())),
    });
  }
  const { headers, central } = layout(members, date);
  const parts: BlobPart[] = headers.flatMap((header, i) => [
    header as Uint8Array<ArrayBuffer>,
    entries[i]?.data ?? new Blob(),
  ]);
  parts.push(central as Uint8Array<ArrayBuffer>);
  return new Blob(parts, { type: 'application/zip' });
}
