import { useCallback, useEffect, useRef, useState } from 'react';
import { EngineError } from '@/platform/errors';
import type { CallOptions, Progress } from '@/platform/worker-rpc';

export type JobState<T> =
  | { status: 'idle' }
  | { status: 'running'; progress?: { done: number; total: number } }
  | { status: 'done'; result: T; ms: number }
  | { status: 'error'; error: EngineError };

/** What a job passes on to the engine calls it makes: progress, and the signal that stops them. */
export type JobCall = Required<CallOptions>;

/**
 * Runs one async job at a time and tracks its state for the UI. `cancel`,
 * `reset`, a newer run or leaving the tool stops the engine calls of the
 * one running (their workers are ended) and ignores its result.
 */
export function useJob<T>() {
  const [state, setState] = useState<JobState<T>>({ status: 'idle' });
  const runId = useRef(0);
  const controller = useRef<AbortController | undefined>(undefined);

  /** Stop the job running, if any, and forget it. */
  const stop = useCallback(() => {
    runId.current++;
    controller.current?.abort();
    controller.current = undefined;
  }, []);

  const run = useCallback(
    async (job: (call: JobCall) => Promise<T>) => {
      stop();
      const id = runId.current;
      const abort = new AbortController();
      controller.current = abort;
      setState({ status: 'running' });
      const onProgress: Progress = (done, total) => {
        if (id === runId.current) setState({ status: 'running', progress: { done, total } });
      };
      const start = performance.now();
      try {
        const result = await job({ onProgress, signal: abort.signal });
        if (id === runId.current)
          setState({ status: 'done', result, ms: performance.now() - start });
      } catch (error) {
        if (id === runId.current) setState({ status: 'error', error: EngineError.from(error) });
      } finally {
        if (controller.current === abort) controller.current = undefined;
      }
    },
    [stop],
  );

  // Leaving the tool stops its job's engine calls. The run isn't forgotten:
  // StrictMode unmounts and mounts again at once in development, and a
  // check started on mount (a handed-over file's) must still finish.
  useEffect(() => () => controller.current?.abort(), []);

  const reset = useCallback(() => {
    stop();
    // Keep the same object when already idle, so callers can reset freely.
    setState((s) => (s.status === 'idle' ? s : { status: 'idle' }));
  }, [stop]);

  // `cancel` reads better on a Cancel button; it is `reset`.
  return { state, run, reset, cancel: reset };
}
