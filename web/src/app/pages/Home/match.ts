import type { ToolManifest } from '@/features/registry';
import { isDocx, isImage, isPdf } from '@/platform/files';

export type Kind = ToolManifest['accepts']['kind'];

/** The one kind all files share, or undefined for a mix or an unknown type. */
export function kindOf(files: readonly File[]): Kind | undefined {
  if (files.length === 0) return undefined;
  if (files.every(isPdf)) return 'pdf';
  if (files.every(isImage)) return 'image';
  if (files.every(isDocx)) return 'docx';
  return undefined;
}

/** Whether any file is not a PDF, an image or a Word document. */
export const hasUnsupported = (files: readonly File[]) =>
  files.some((f) => !isPdf(f) && !isImage(f) && !isDocx(f));

/**
 * Tools that take these files, in list order. A password-protected PDF gets
 * only the tools that open it (Unlock); one with permission limits lists them first.
 */
export function matchTools(
  tools: readonly ToolManifest[],
  kind: Kind,
  count: number,
  protection?: 'password' | 'restricted',
  /** The files are within the size limit only one at a time. */
  largeTogether = false,
): ToolManifest[] {
  const fit = tools.filter(
    ({ accepts }) =>
      accepts.kind === kind &&
      (accepts.multiple || count === 1) &&
      (!largeTogether || accepts.oneAtATime),
  );
  const opens = fit.filter((t) => t.accepts.locked);
  if (protection === 'password') return opens;
  if (protection === 'restricted') return [...opens, ...fit.filter((t) => !t.accepts.locked)];
  return fit;
}
