/**
 * Minimal ZIP writer (APPNOTE 6.3.x): entries are stored uncompressed, which
 * suits PDFs (already compressed) and keeps this tiny. Without ZIP64, an
 * archive holds at most 65,535 entries and 4 GiB.
 */
import { EngineError } from './errors';

export interface ZipEntry {
  name: string;
  data: Uint8Array;
}

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

/** CRC-32 (IEEE 802.3), as ZIP requires. */
export function crc32(data: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of data) crc = (CRC_TABLE[(crc ^ byte) & 0xff] as number) ^ (crc >>> 8);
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

/** Build a ZIP archive. Names are stored as UTF-8. */
export function zip(entries: ZipEntry[], date = new Date()): Uint8Array {
  const encoder = new TextEncoder();
  const [time, day] = dosDateTime(date);
  const files = entries.map((e) => ({
    ...e,
    nameBytes: encoder.encode(e.name),
    crc: crc32(e.data),
  }));
  const localSize = files.reduce((n, f) => n + 30 + f.nameBytes.length + f.data.length, 0);
  const centralSize = files.reduce((n, f) => n + 46 + f.nameBytes.length, 0);
  if (files.length > 0xffff) {
    throw new EngineError(
      'too_many_files',
      'That would make more than 65,535 files. Put more pages in each file.',
    );
  }
  if (localSize + centralSize + 22 > 0xffffffff) {
    throw new EngineError(
      'too_large',
      'The files add up to more than 4 GB, the most a ZIP file can hold.',
    );
  }
  const out = new Uint8Array(localSize + centralSize + 22);
  const view = new DataView(out.buffer);
  let pos = 0;
  const u16 = (v: number) => {
    view.setUint16(pos, v, true);
    pos += 2;
  };
  const u32 = (v: number) => {
    view.setUint32(pos, v, true);
    pos += 4;
  };
  const bytes = (b: Uint8Array) => {
    out.set(b, pos);
    pos += b.length;
  };
  // version needed 2.0, flag bit 11 = UTF-8 names, method 0 = stored
  const common = (f: (typeof files)[number]) => {
    u16(20);
    u16(0x0800);
    u16(0);
    u16(time);
    u16(day);
    u32(f.crc);
    u32(f.data.length);
    u32(f.data.length);
    u16(f.nameBytes.length);
    u16(0);
  };

  const offsets: number[] = [];
  for (const f of files) {
    offsets.push(pos);
    u32(0x04034b50);
    common(f);
    bytes(f.nameBytes);
    bytes(f.data);
  }
  const centralStart = pos;
  files.forEach((f, i) => {
    u32(0x02014b50);
    u16(20); // version made by
    common(f);
    u16(0); // comment length
    u16(0); // disk number
    u16(0); // internal attributes
    u32(0); // external attributes
    u32(offsets[i] as number);
    bytes(f.nameBytes);
  });
  const centralLength = pos - centralStart;
  u32(0x06054b50);
  u16(0);
  u16(0);
  u16(files.length);
  u16(files.length);
  u32(centralLength);
  u32(centralStart);
  u16(0);
  return out;
}
