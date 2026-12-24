import { useEffect, useState } from 'react';
import { EngineError, retryable } from '@/platform/errors';
import type { FileItem } from '@/platform/files';

/** A check on one file: what's wrong with it, or `undefined` when it's fine. */
export type FileCheck = (file: File) => Promise<string | undefined>;

/**
 * Checks each file as it's added, one at a time, so a damaged or protected
 * file is flagged in the list before the tool runs. A check that fails for
 * a passing reason (memory, a download) flags nothing: the run itself then
 * reports it, with Try again. Returns each item's problem by id, and
 * whether every file has been checked and none has a problem.
 */
export function useFileChecks(items: readonly FileItem[], check: FileCheck) {
  const [checked, setChecked] = useState<ReadonlyMap<string, string | null>>(new Map());
  const next = items.find((item) => !checked.has(item.id));

  useEffect(() => {
    if (!next) return;
    let current = true;
    check(next.file)
      .catch((error: unknown) => {
        const e = EngineError.from(error);
        return retryable(e) ? undefined : e.message;
      })
      .then((problem) => {
        if (!current) return;
        setChecked((map) => {
          // Keep only the files still in the list.
          const kept = new Map([...map].filter(([id]) => items.some((item) => item.id === id)));
          return kept.set(next.id, problem ?? null);
        });
      });
    return () => {
      current = false;
    };
  }, [next, items, check]);

  const problems = new Map<string, string>();
  for (const item of items) {
    const problem = checked.get(item.id);
    if (problem) problems.set(item.id, problem);
  }
  return { problems, ready: next === undefined && problems.size === 0 };
}
