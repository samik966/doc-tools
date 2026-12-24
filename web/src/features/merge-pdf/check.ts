import { encryption } from '@/engines/pdf/client';
import { EngineError, retryable, UNSUPPORTED_ENCRYPTION } from '@/platform/errors';

/** What stops a PDF from being merged: a password, an unsupported encryption, damage. */
export async function checkPdf(file: File): Promise<string | undefined> {
  try {
    const kind = await encryption(await file.arrayBuffer());
    if (kind === 'password') return 'Password-protected. Unlock it first, then add it again.';
    if (kind === 'unsupported') return UNSUPPORTED_ENCRYPTION;
    return undefined;
  } catch (error) {
    const e = EngineError.from(error);
    // A passing failure isn't the file's problem: useFileChecks lets it through.
    if (retryable(e)) throw e;
    // The engine's message counts files from 1, which means nothing on a row.
    return e.code === 'invalid_pdf'
      ? 'Not a valid PDF, or too damaged to read. If it opens elsewhere, save a new copy from there and add it again.'
      : e.message;
  }
}
