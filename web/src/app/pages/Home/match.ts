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

/**
 * Tools that take these files, in list order. A locked PDF (password or
 * permission limits) puts the tools that open locked files first.
 */
export function matchTools(
  tools: readonly ToolManifest[],
  kind: Kind,
  count: number,
  locked = false,
): ToolManifest[] {
  const fit = tools.filter(
    ({ accepts }) => accepts.kind === kind && (accepts.multiple || count === 1),
  );
  if (!locked) return fit;
  return [...fit.filter((t) => t.accepts.locked), ...fit.filter((t) => !t.accepts.locked)];
}
