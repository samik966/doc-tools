/**
 * Independent items worked on by several workers at once: a batch of images
 * encodes in about a third of the time on four cores (ADR 0027).
 */
import { EngineError } from './errors';
import { batchMemory } from './limits';
import type { CallOptions } from './worker-rpc';

/** Most workers a pool starts: beyond four, memory grows faster than speed. */
const MOST = 4;

/**
 * Workers to run at once: one per core, less one for the page itself, at
 * most four. `hardwareConcurrency` is absent (or 0) in some browsers: two then.
 */
export function poolSize(cores = globalThis.navigator?.hardwareConcurrency): number {
  return Math.max(1, Math.min(MOST, (cores || 3) - 1));
}

/**
 * Workers for a batch whose workers each need `bytes` at once: as many as
 * fit `budget`, at most `most`, always one.
 */
export function slotsWithin(bytes: number, budget = batchMemory(), most = poolSize()): number {
  return Math.max(1, Math.min(most, Math.floor(budget / Math.max(bytes, 1))));
}

/** Failures of a worker short of memory, which one worker at a time may avoid. */
const SHORT = new Set(['worker_crashed', 'engine_stopped', 'out_of_memory']);

/**
 * Failures that, with several workers running, may only mean memory ran
 * short: a file the browser can't find the memory to read, a canvas it
 * can't allocate. A damaged image (`unreadable_image`) isn't counted: one
 * would cost the rest of its batch the pool.
 */
const SHORT_WITH_SEVERAL = new Set(['file_unreadable', 'too_large']);

/**
 * Whether `error` is a worker running short of memory: worth a second try on
 * one worker, where the failures in `SHORT_WITH_SEVERAL` are the item's own.
 */
export function shortOfMemory(error: unknown, several = false): boolean {
  if (!(error instanceof EngineError)) return false;
  return SHORT.has(error.code) || (several && SHORT_WITH_SEVERAL.has(error.code));
}

/**
 * Run `work` on every item, at most `slots` at once, each in a slot of its
 * own (`slot` is 0 to `slots` - 1, to pick that slot's worker). Results keep
 * the items' order. Progress counts items done. The first error, or an abort
 * of `call.signal`, stops handing out items and rejects once those under way
 * have settled.
 */
export async function inPool<T, R>(
  items: readonly T[],
  slots: number,
  work: (item: T, index: number, slot: number) => Promise<R>,
  call: CallOptions = {},
): Promise<R[]> {
  const results = new Array<R>(items.length);
  let next = 0;
  let done = 0;
  let failure: unknown;
  const stopped = () => failure !== undefined || call.signal?.aborted;
  const run = async (slot: number) => {
    while (!stopped() && next < items.length) {
      const index = next++;
      try {
        results[index] = await work(items[index] as T, index, slot);
      } catch (error) {
        failure ??= error;
        return;
      }
      call.onProgress?.(++done, items.length);
    }
  };
  await Promise.all(Array.from({ length: Math.min(slots, items.length) }, (_, slot) => run(slot)));
  // A cancel is a cancel, whatever failed while it landed.
  if (call.signal?.aborted) throw new EngineError('cancelled', 'Stopped.');
  if (failure !== undefined) throw failure;
  return results;
}

/**
 * `inPool`, then, if a worker ran short of memory while several ran, the
 * items not done yet again on one worker (slot 0), as before the pool: the
 * estimate was low for these files. `beforeRetry` ends the other workers, so
 * their memory is given back first.
 * The items already done are kept, so an item that fails for another reason
 * (a damaged page) fails again at once. Progress counts across both.
 */
export async function inPoolOrOne<T, R>(
  items: readonly T[],
  slots: number,
  work: (item: T, index: number, slot: number) => Promise<R>,
  call: CallOptions,
  beforeRetry: () => void | Promise<void>,
): Promise<R[]> {
  const results = new Array<R>(items.length);
  const done = new Array<boolean>(items.length).fill(false);
  let count = 0;
  const run = (indices: number[], parallel: number) =>
    inPool(
      indices,
      parallel,
      async (index, _, slot) => {
        results[index] = await work(items[index] as T, index, slot);
        done[index] = true;
      },
      { signal: call.signal, onProgress: () => call.onProgress?.(++count, items.length) },
    );
  try {
    await run([...items.keys()], slots);
  } catch (error) {
    const several = Math.min(slots, items.length) > 1;
    if (!several || !shortOfMemory(error, true) || call.signal?.aborted) throw error;
    await beforeRetry();
    await run(
      [...items.keys()].filter((index) => !done[index]),
      1,
    );
  }
  return results;
}
