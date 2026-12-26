/**
 * The AES the PDF engine leaves to the browser (ADR 0030): its large
 * streams, encrypted or decrypted with Web Crypto, whose AES is hardware
 * backed and many times faster than AES in wasm.
 */
import { EngineError } from '@/platform/errors';

/** A document with its AES still to do, as the engine's `Pending` gives it. */
export interface PendingAes {
  bytes: Uint8Array;
  /** AES-256 key of every job. */
  key: Uint8Array;
  /** The jobs decrypt (else they encrypt). */
  decrypt: boolean;
  /** Three numbers a job: where it starts, the plaintext's length, the tail's length. */
  places: Uint32Array;
  /** 16 bytes a job. */
  ivs: Uint8Array;
  /** Decrypt only: each ciphertext's end, padding included, one after another. */
  tails: Uint8Array;
}

/**
 * Streams this long or longer are left to Web Crypto, below it a call costs
 * more than AES in wasm. Without Web Crypto (a page not served securely),
 * none are.
 */
export function aesInBrowserFrom(): number {
  return globalThis.crypto?.subtle ? 16 * 1024 : 0xffffffff;
}

const broken = () =>
  new EngineError(
    'invalid_pdf',
    "File 1 isn't a valid PDF or is too damaged to read. If it opens elsewhere, save a new copy from there and try again.",
  );

/**
 * Do the jobs in place, AES-256-CBC with PKCS #7 padding: encrypt each
 * plaintext into the room after it, or decrypt each ciphertext (its start in
 * place, its end in `tails`) into its start. The document is not to be used
 * if this fails.
 */
export async function runAes(p: PendingAes): Promise<Uint8Array> {
  const { bytes, places, ivs, tails } = p;
  if (places.length === 0) return bytes;
  const use = p.decrypt ? 'decrypt' : 'encrypt';
  const key = await crypto.subtle.importKey(
    'raw',
    p.key as Uint8Array<ArrayBuffer>,
    'AES-CBC',
    false,
    [use],
  );
  let tailAt = 0;
  for (let job = 0; job * 3 < places.length; job++) {
    const at = places[job * 3] ?? 0;
    const len = places[job * 3 + 1] ?? 0;
    const tail = places[job * 3 + 2] ?? 0;
    const iv = ivs.subarray(job * 16, job * 16 + 16) as Uint8Array<ArrayBuffer>;
    let out: ArrayBuffer;
    if (p.decrypt) {
      const cipher = new Uint8Array(len + tail);
      cipher.set(bytes.subarray(at, at + len));
      cipher.set(tails.subarray(tailAt, tailAt + tail), len);
      tailAt += tail;
      try {
        out = await crypto.subtle.decrypt({ name: 'AES-CBC', iv }, key, cipher);
      } catch {
        throw broken();
      }
      if (out.byteLength !== len) throw broken();
    } else {
      const plain = bytes.subarray(at, at + len) as Uint8Array<ArrayBuffer>;
      out = await crypto.subtle.encrypt({ name: 'AES-CBC', iv }, key, plain);
      // Never leave plaintext where the ciphertext belongs.
      if (
        out.byteLength !== (Math.floor(len / 16) + 1) * 16 ||
        at + out.byteLength > bytes.length
      ) {
        throw new EngineError(
          'bad_request',
          'Something went wrong. Reload the page and try again.',
        );
      }
    }
    bytes.set(new Uint8Array(out), at);
  }
  return bytes;
}
