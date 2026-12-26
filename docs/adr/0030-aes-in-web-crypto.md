# 0030. Protect and Unlock: the AES of large streams in Web Crypto

- Status: accepted
- Date: 2026-12-26

## Context
Protecting a 100 MB PDF of photos took 4.3 s in Chromium and unlocking it 2.5 s, though natively the copy around the AES takes under 0.1 s.

- Protect encrypts with RustCrypto `aes` (ADR 0007). Wasm has no AES instructions, and its software backend can't run CBC encryption's blocks in parallel: about 3 s per 100 MB.
- Unlock decrypts inside `hayro-syntax` (`Stream::raw_data`), whose AES is a byte-wise port of pdf.js: 95% of the time natively, about 2 s per 100 MB in wasm.
- Web Crypto's AES-CBC is hardware backed: 0.2 s per 100 MB to encrypt, 0.14 s to decrypt, in V8. A call costs about 46 µs, more than wasm takes for a few kilobytes.

## Decision
The engine writes the document around its large streams and returns the AES still to do (`pdf_ops::pending`); the PDF worker does it with Web Crypto (`engines/pdf/aes.ts`) before the document is used.

- Streams of 16 KB or more are left (`aesInBrowserFrom`); smaller ones, strings and the key derivation stay in the engine. Without Web Crypto (a page not served securely) none are.
- A job is the stream's place in the output, its plaintext length and IV, all under the document's one AES-256 key, CBC with PKCS #7 padding.
  - Protect writes the IV, the plaintext and room for the padding; the ciphertext replaces them. The `/Length` is the ciphertext's, known in advance.
  - Unlock writes the ciphertext's first bytes, as long as the plaintext, and keeps the rest (up to a block) with the job; the plaintext replaces them. The engine decrypts the last block to learn the padding, so `/Length` is right.
- For Unlock, the engine reads the source's file key itself (revision 6: algorithms 2.A, 11 and 12, with the user then the owner password) and finds each stream's ciphertext where the parser finds it (its `/Length`, then `endstream`). Anything else (AES-128 and RC4 files, streams in a crypt filter or with a wrong length, unencrypted metadata, padding that doesn't check) is decrypted by the parser, as before.
- Native callers and tests run the jobs in Rust (`Pending::finish`); `protect` and `unlock` keep their signatures and do so. Tests check that both paths give the same bytes.
- A job that fails ends the operation with an error: a document with plaintext where ciphertext belongs is never returned.

## Consequences
- 100 MB of photos: Protect 4.3 → 0.7 s, Unlock 2.5 → 0.7 s in Chromium. Natively Unlock 1.3 → 0.13 s. Small documents are unchanged (about 0.15 s for 5100 text pages).
- Peak tab memory on 100 MB rises by about 80 MB for Protect and 130 MB for Unlock: Web Crypto returns each stream's result in a new buffer, collected later.
- The file key is handed to the worker's JavaScript, which already holds the document; it is imported as a non-extractable `CryptoKey`.
- The PDF engine budget rises from 252 000 to 256 000 bytes gzip (AES decryption and the job list, 3.7 KB), and the worker budget from 11 000 to 11 500.
