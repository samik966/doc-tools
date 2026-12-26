import { afterEach, describe, expect, it, vi } from 'vitest';
import { aesInBrowserFrom, runAes } from './aes';

const key = new Uint8Array(32).fill(3);
const iv = new Uint8Array(16).fill(5);
const plain = new TextEncoder().encode('Stream data, longer than one block of sixteen bytes.');
const padded = (Math.floor(plain.length / 16) + 1) * 16;
// openssl enc -aes-256-cbc -K 0303… -iv 0505…
const expected = Uint8Array.from(
  '8d3ab817a7118f7861ddb5ef892ab0103dcbe2f55dcdb86c21bfea7dd6b8592b2fe276fa5bb706d23b486a595da70efec184010b972f42bec254407b7700550b'.match(
    /../g,
  ) ?? [],
  (h) => Number.parseInt(h, 16),
);

/** `head`, then `body` and room up to `room` bytes, then `tail`. */
function document(body: Uint8Array, room: number): Uint8Array {
  const bytes = new Uint8Array(5 + room + 5);
  bytes.set(new TextEncoder().encode('head '));
  bytes.set(body, 5);
  bytes.set(new TextEncoder().encode(' tail'), 5 + room);
  return bytes;
}

describe('runAes', () => {
  it('encrypts a plaintext into the room after it', async () => {
    const bytes = await runAes({
      bytes: document(plain, padded),
      key,
      decrypt: false,
      places: Uint32Array.of(5, plain.length, 0),
      ivs: iv,
      tails: new Uint8Array(),
    });
    expect(bytes.subarray(5, 5 + padded)).toEqual(expected);
    expect(new TextDecoder().decode(bytes.subarray(5 + padded))).toBe(' tail');
  });

  it('decrypts a ciphertext from its start in place and its end aside', async () => {
    const job = {
      bytes: document(expected.subarray(0, plain.length), plain.length),
      key,
      decrypt: true,
      places: Uint32Array.of(5, plain.length, padded - plain.length),
      ivs: iv,
      tails: expected.slice(plain.length),
    };
    const bytes = await runAes(job);
    expect(bytes.subarray(5, 5 + plain.length)).toEqual(plain);

    const wrong = { ...job, bytes: document(expected.subarray(0, plain.length), plain.length) };
    await expect(runAes({ ...wrong, key: new Uint8Array(32) })).rejects.toMatchObject({
      code: 'invalid_pdf',
    });
  });

  it('leaves a document without jobs as it is', async () => {
    const bytes = new Uint8Array([1, 2, 3]);
    const out = await runAes({
      bytes,
      key,
      decrypt: false,
      places: new Uint32Array(),
      ivs: new Uint8Array(),
      tails: new Uint8Array(),
    });
    expect(out).toBe(bytes);
  });
});

describe('aesInBrowserFrom', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('leaves large streams to Web Crypto, and none without it', () => {
    expect(aesInBrowserFrom()).toBe(16 * 1024);
    // Not served securely: no `crypto.subtle`.
    vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
    expect(aesInBrowserFrom()).toBe(0xffffffff);
  });
});
