import type { ToolManifest } from '@/features/registry';
import { isImage, isPdf } from '@/platform/files';

export type Kind = ToolManifest['accepts']['kind'];

/** The one kind all files share, or undefined for a mix or an unknown type. */
export function kindOf(files: readonly File[]): Kind | undefined {
  if (files.length === 0) return undefined;
  if (files.every(isPdf)) return 'pdf';
  if (files.every(isImage)) return 'image';
  return undefined;
}

/** Whether any file is neither a PDF nor an image. */
export const hasUnsupported = (files: readonly File[]) =>
  files.some((f) => !isPdf(f) && !isImage(f));

/**
 * Tools that take these files, in list order. A password-protected PDF gets
 * only the tools that open it (Unlock); one with permission limits lists them first.
 */
export function matchTools(
  tools: readonly ToolManifest[],
  kind: Kind,
  count: number,
  protection?: 'password' | 'restricted',
): ToolManifest[] {
  const fit = tools.filter(
    ({ accepts }) => accepts.kind === kind && (accepts.multiple || count === 1),
  );
  const opens = fit.filter((t) => t.accepts.locked);
  if (protection === 'password') return opens;
  if (protection === 'restricted') return [...opens, ...fit.filter((t) => !t.accepts.locked)];
  return fit;
}
