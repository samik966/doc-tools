import { useEffect, useState } from 'react';
import { EngineError } from '@/platform/errors';

/**
 * Opens `file` with `open` (an engine's, such as the render engine's `openDocument`) while it is
 * chosen, and closes it after. `reopen` tries again after an error. `open` must keep its identity.
 */
export function useOpenDocument<T extends { close(): void }>(
  file: File | undefined,
  open: (file: File) => Promise<T>,
) {
  const [doc, setDoc] = useState<T>();
  const [error, setError] = useState<EngineError>();
  // A new object for each attempt, so reopening the same file runs the effect again.
  const [attempt, setAttempt] = useState<{ file: File }>();
  useEffect(() => setAttempt(file && { file }), [file]);
  useEffect(() => {
    setDoc(undefined);
    setError(undefined);
    const file = attempt?.file;
    if (!file) return;
    let opened: T | undefined;
    let cancelled = false;
    open(file).then(
      (d) => {
        if (cancelled) return d.close();
        opened = d;
        setDoc(d);
      },
      (e: unknown) => !cancelled && setError(EngineError.from(e)),
    );
    return () => {
      cancelled = true;
      opened?.close();
    };
  }, [attempt, open]);
  const reopen = () => setAttempt(file && { file });
  return { doc, error, reopen };
}
