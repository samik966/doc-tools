import { useEffect, useState } from 'react';
import { EngineError } from '@/platform/errors';
import type { FileItem } from '@/platform/files';

/** A check on one file: what's wrong with it, or `undefined` when it's fine. */
export type FileCheck = (file: File) => Promise<string | undefined>;

/**
 * Checks each file as it's added, one at a time, so a damaged or protected
 * file is flagged in the list before the tool runs. Returns each item's
 * problem by id, and whether any check is still running.
 */
export function useFileChecks(items: readonly FileItem[], check: FileCheck) {
  const [problems, setProblems] = useState<ReadonlyMap<string, string | null>>(new Map());
  const next = items.find((item) => !problems.has(item.id));

  useEffect(() => {
    if (!next) return;
    let current = true;
    check(next.file)
      .catch((error: unknown) => EngineError.from(error).message)
      .then((problem) => {
        if (current) setProblems((map) => new Map(map).set(next.id, problem ?? null));
      });
    return () => {
      current = false;
    };
  }, [next, check]);

  const found = new Map<string, string>();
  for (const item of items) {
    const problem = problems.get(item.id);
    if (problem) found.set(item.id, problem);
  }
  return { problems: found, checking: next !== undefined };
}
