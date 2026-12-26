# 0007. Encrypt PDFs with RustCrypto inside the engine

- Status: accepted
- Date: 2026-12-19

## Context
Protect writes AES-256 encryption (standard security handler, revision 6, ISO 32000-2 §7.6.4). Every string and stream in the output is encrypted with one file key, using AES-256-CBC. The `/Encrypt` dictionary needs several primitives:
- the revision 6 password hash (algorithm 2.B), which is SHA-256, SHA-384 and SHA-512 over at least 64 rounds of unpadded AES-128-CBC;
- the file key wrapped under each password (AES-256-CBC, zero IV);
- `/Perms`, one AES-256 block.

Reading is already covered: `hayro-syntax` decrypts every standard revision. Its AES and SHA-2 code is private to that crate.

## Options
Measured on the real PDF engine (wasm-opt `-Oz`, gzip -9).

| | RustCrypto (`aes`, `cbc`, `sha2`) | WebCrypto (`SubtleCrypto`) | Own AES and SHA-2 |
|---|---|---|---|
| Engine size | +11.8 KB gz (153.6 → 165.4 KB, including the handler, compact backends) | +0 | ~+8 KB gz (estimate) |
| Data flow | synchronous, inside the importer | async only: the engine lists every string and stream, JS encrypts them, the engine assembles the file (strings sit inside dictionaries, so every object is rewritten) | synchronous |
| Primitives | all | no unpadded CBC or ECB: emulated by truncating padded CBC | all |
| Review | widely used, audited (`aes`), constant-time on wasm (fixsliced, no tables) | browser-native | new crypto code to get right and keep constant-time |

## Decision
RustCrypto `aes` 0.9.4, `cbc` 0.2.1 (`alloc`, `block-padding`) and `sha2` 0.11.3, with default features off. All are MIT OR Apache-2.0, and their transitive crates are from the same project.
- The PDF engine builds them with their compact software backends (`engine/wasm/pdf/rustflags`: `aes_backend_soft` and `sha2_backend_soft` set to `compact`), 5 KB gz smaller than the unrolled defaults; protect runs no slower natively, and SHA-2 only hashes passwords.
- The handler lives in `pdf-ops/src/crypt.rs`.
- `Output::encrypted` turns it on. The importer seals each string and stream as it writes it, so nothing is held twice.
- Randomness comes from 32 bytes of `crypto.getRandomValues`, passed in by the worker. AES-256 in counter mode stretches it into the file key, salts and IVs. The engine stays free of `getrandom` and JS imports.
- Passwords are prepared in JS (`engines/pdf/password.ts`): SASLprep mapping, then NFKC, then UTF-8. Only the first 127 bytes count.

## Consequences
- Protected files are PDF 2.0, the format Acrobat X and later and current viewers read; tests open them with qpdf and hayro. Older revisions (RC4, AES-128) are read but never written.
- Permission limits are honoured by viewers, not enforced by the cryptography: anyone who can open the file can decrypt it. The tool says so.
- A file with an open password must be unlocked before other tools accept it. Owner-only files open everywhere as before.
- Unlock tries the prepared password, then the password as typed: `hayro-syntax` converts revision 2–4 passwords to PDFDocEncoding, which SASLprep would otherwise change.
- Encryption throughput is AES in software, serial CBC: about 40 MB/s natively, slower in wasm. It runs in the worker. ADR 0030 moves the AES of large streams to Web Crypto.
- The PDF engine budget rises from 160 000 to 168 000 bytes gzip.
