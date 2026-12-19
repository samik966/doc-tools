/**
 * Password preparation for AES-256 encryption (ISO 32000-2 §7.6.4.3.3):
 * SASLprep (RFC 4013) without its bidirectional and prohibited-character
 * checks, then UTF-8. Applied to every password, so a password typed on one
 * keyboard opens the file when typed on another.
 */

/** Non-ASCII spaces (RFC 3454 C.1.2), mapped to U+0020. */
const SPACES = /[\u00A0\u1680\u2000-\u200B\u202F\u205F\u3000]/g;

/** Characters that map to nothing (RFC 3454 B.1). Some are combining marks, so not a regex class. */
const NOTHING = new Set([
  0xad,
  0x34f,
  0x1806,
  0x180b,
  0x180c,
  0x180d,
  0x200c,
  0x200d,
  0x2060,
  0xfeff,
  ...Array.from({ length: 16 }, (_, i) => 0xfe00 + i),
]);

export function preparePassword(password: string): string {
  const kept = Array.from(password.replace(SPACES, ' '))
    .filter((c) => !NOTHING.has(c.codePointAt(0) ?? 0))
    .join('');
  return kept.normalize('NFKC');
}
