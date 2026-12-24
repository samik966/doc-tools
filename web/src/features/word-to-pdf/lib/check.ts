import { EngineError } from '@/platform/errors';

/** OLE compound file: Word 97–2003, or a .docx saved with a password. */
const OLE = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
/** ZIP local file header: every .docx starts with one. */
const ZIP = [0x50, 0x4b, 0x03, 0x04];

const startsWith = (head: Uint8Array, magic: number[]) => magic.every((b, i) => head[i] === b);

/** Tells an old or locked Word file, or one that isn't Word at all, from its first bytes. */
export async function checkDocx(file: File): Promise<void> {
  const head = new Uint8Array(await file.slice(0, 8).arrayBuffer());
  if (startsWith(head, OLE)) {
    // As the engine says it (engine/crates/docx/src/error.rs).
    throw new EngineError(
      'legacy_doc',
      'This is a Word 97–2003 document or a password-protected one. Save it as .docx without a password, then try again.',
    );
  }
  if (!startsWith(head, ZIP)) {
    throw new EngineError('bad_docx', "This file isn't a Word document (.docx), or it's damaged.");
  }
}
