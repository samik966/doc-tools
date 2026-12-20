import { useCallback, useRef, useState } from 'react';
import { EngineError } from '@/platform/errors';

export type JobState<T> =
  | { status: 'idle' }
  | { status: 'running' }
  | { status: 'done'; result: T; ms: number }
  | { status: 'error'; error: EngineError };

/**
 * Runs one async job at a time and tracks its state for the UI.
 * A newer run makes the result of an older one irrelevant (it's ignored).
 */
export function useJob<T>() {
  const [state, setState] = useState<JobState<T>>({ status: 'idle' });
  const runId = useRef(0);

  const run = useCallback(async (job: () => Promise<T>) => {
    const id = ++runId.current;
    setState({ status: 'running' });
    const start = performance.now();
    try {
      const result = await job();
      if (id === runId.current) setState({ status: 'done', result, ms: performance.now() - start });
    } catch (error) {
      if (id === runId.current) setState({ status: 'error', error: EngineError.from(error) });
    }
  }, []);

  const reset = useCallback(() => {
    runId.current++;
    // Keep the same object when already idle, so callers can reset freely.
    setState((s) => (s.status === 'idle' ? s : { status: 'idle' }));
  }, []);

  return { state, run, reset };
}
