import { describe, expect, it } from 'vitest';
import { crc32, deflatePieces, zip, zipBlobs, zipDeflated } from './zip';

const text = (s: string) => new TextEncoder().encode(s);

describe('crc32', () => {
  it('matches the standard check value', () => {
    expect(crc32(text('123456789'))).toBe(0xcbf43926);
    expect(crc32(new Uint8Array())).toBe(0);
  });

  it('checks data a piece at a time', () => {
    expect(crc32(text('6789'), crc32(text('12345')))).toBe(0xcbf43926);
  });
});

describe('deflatePieces', () => {
  const inflate = async (packed: Uint8Array) =>
    new Uint8Array(
      await new Response(
        new Blob([packed as Uint8Array<ArrayBuffer>])
          .stream()
          .pipeThrough(new DecompressionStream('deflate-raw')),
      ).arrayBuffer(),
    );

  it('deflates the pieces as one entry, with their size and CRC', async () => {
    const pieces = ['<w:document>', '<w:p>a</w:p>'.repeat(500), '</w:document>'].map(text);
    let i = 0;
    const entry = await deflatePieces('word/document.xml', () => pieces[i++] ?? new Uint8Array());
    const whole = text(pieces.map((p) => new TextDecoder().decode(p)).join(''));
    expect(entry.size).toBe(whole.length);
    expect(entry.crc).toBe(crc32(whole));
    expect(await inflate(entry.packed)).toEqual(whole);

    const archive = await zipDeflated([entry]);
    const view = new DataView(archive.buffer);
    expect(view.getUint16(8, true)).toBe(8);
    expect(view.getUint32(14, true)).toBe(crc32(whole));
    expect(view.getUint32(22, true)).toBe(whole.length);
  });

  it('refuses an entry larger than ZIP holds without ZIP64', async () => {
    const entry = { name: 'big.xml', packed: text('x'), size: 2 ** 32, crc: 0 };
    await expect(zipDeflated([entry])).rejects.toMatchObject({ code: 'too_large' });
  });

  it("gives the source's failure", async () => {
    let i = 0;
    const run = deflatePieces('x', () => {
      if (i++ > 1) throw new Error('engine_stopped: x');
      return text('abc');
    });
    await expect(run).rejects.toThrow('engine_stopped');
  });
});

describe('zip', () => {
  it('stores entries with a central directory pointing at them', () => {
    const archive = zip(
      [
        { name: 'a.pdf', data: text('hello') },
        { name: 'ü.pdf', data: text('') },
      ],
      new Date(2026, 0, 2, 3, 4, 6),
    );
    const view = new DataView(archive.buffer);
    const eocd = archive.length - 22;
    expect(view.getUint32(eocd, true)).toBe(0x06054b50);
    expect(view.getUint16(eocd + 10, true)).toBe(2);
    const central = view.getUint32(eocd + 16, true);
    expect(view.getUint32(central, true)).toBe(0x02014b50);
    // The central directory runs exactly up to the end record.
    expect(central + view.getUint32(eocd + 12, true)).toBe(eocd);

    // First local header: signature, stored, CRC, size, name, then the data.
    expect(view.getUint32(0, true)).toBe(0x04034b50);
    expect(view.getUint16(8, true)).toBe(0);
    expect(view.getUint32(14, true)).toBe(crc32(text('hello')));
    expect(view.getUint32(18, true)).toBe(5);
    expect(new TextDecoder().decode(archive.subarray(30, 35))).toBe('a.pdf');
    expect(new TextDecoder().decode(archive.subarray(35, 40))).toBe('hello');
    // 2026-01-02 03:04:06
    expect(view.getUint16(10, true)).toBe((3 << 11) | (4 << 5) | 3);
    expect(view.getUint16(12, true)).toBe((46 << 9) | (1 << 5) | 2);
  });

  it('refuses more entries than a ZIP can index', () => {
    const entries = Array.from({ length: 0x10000 }, () => ({ name: 'a', data: new Uint8Array() }));
    expect(() => zip(entries)).toThrow('more than 65,535 files');
  });

  it('builds the same archive from Blobs', async () => {
    const date = new Date(2026, 0, 2, 3, 4, 6);
    const entries = [
      { name: 'a.png', data: text('hello') },
      { name: 'b.png', data: text('world!') },
    ];
    const blob = await zipBlobs(
      entries.map((e) => ({ name: e.name, data: new Blob([e.data]) })),
      date,
    );
    expect(blob.type).toBe('application/zip');
    expect(new Uint8Array(await blob.arrayBuffer())).toEqual(zip(entries, date));
  });

  it('deflates entries, keeping the original size and checksum', async () => {
    const data = text('abc'.repeat(100));
    const archive = await zipDeflated([{ name: 'a.xml', data }]);
    const view = new DataView(archive.buffer);
    expect(view.getUint16(8, true)).toBe(8);
    expect(view.getUint32(14, true)).toBe(crc32(data));
    const packed = view.getUint32(18, true);
    expect(packed).toBeLessThan(300);
    expect(view.getUint32(22, true)).toBe(300);
    const body = archive.subarray(35, 35 + packed);
    const back = new Blob([body as Uint8Array<ArrayBuffer>])
      .stream()
      .pipeThrough(new DecompressionStream('deflate-raw'));
    expect(new Uint8Array(await new Response(back).arrayBuffer())).toEqual(data);
    // The central directory starts right after the data.
    expect(view.getUint32(archive.length - 22 + 16, true)).toBe(35 + packed);
  });

  it('stores entries marked to store', async () => {
    const data = text('abc'.repeat(100));
    const archive = await zipDeflated([{ name: 'a.jpg', data, store: true }]);
    const view = new DataView(archive.buffer);
    expect(view.getUint16(8, true)).toBe(0);
    expect(view.getUint32(18, true)).toBe(300);
    expect(archive.subarray(35, 335)).toEqual(data);
  });
});
