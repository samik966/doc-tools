import { describe, expect, it } from 'vitest';
import { EngineError } from './errors';
import { inPool, inPoolOrOne, poolSize, shortOfMemory, slotsWithin } from './pool';

const later = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

describe('poolSize', () => {
  it('leaves a core to the page, at most four workers, at least one', () => {
    expect(poolSize(8)).toBe(4);
    expect(poolSize(4)).toBe(3);
    expect(poolSize(1)).toBe(1);
    // Unknown: two.
    expect(poolSize(0)).toBe(2);
  });
});

describe('inPool', () => {
  it('runs at most `slots` at once, each in its own slot, and keeps the order', async () => {
    let running = 0;
    let most = 0;
    const busy = new Set<number>();
    const progress: number[] = [];
    const results = await inPool(
      [30, 10, 20, 5, 15],
      2,
      async (ms, index, slot) => {
        expect(busy.has(slot)).toBe(false);
        busy.add(slot);
        most = Math.max(most, ++running);
        await later(ms);
        running--;
        busy.delete(slot);
        return index * 10;
      },
      { onProgress: (done) => progress.push(done) },
    );
    expect(results).toEqual([0, 10, 20, 30, 40]);
    expect(most).toBe(2);
    expect(progress).toEqual([1, 2, 3, 4, 5]);
  });

  it('stops handing out items after an error, and rejects with it', async () => {
    const started: number[] = [];
    const run = inPool([1, 2, 3, 4, 5], 2, async (n) => {
      started.push(n);
      await later(5);
      if (n === 1) throw new Error('bad');
      return n;
    });
    await expect(run).rejects.toThrow('bad');
    expect(started).toEqual([1, 2]);
  });

  it('rejects as cancelled when an item fails while the abort lands', async () => {
    const controller = new AbortController();
    const run = inPool(
      [1, 2],
      2,
      async (n) => {
        if (n === 1) throw new EngineError('worker_crashed', 'x');
        controller.abort();
        return n;
      },
      { signal: controller.signal },
    );
    await expect(run).rejects.toMatchObject({ code: 'cancelled' });
  });

  it('stops on abort', async () => {
    const controller = new AbortController();
    const started: number[] = [];
    const run = inPool(
      [1, 2, 3, 4],
      1,
      async (n) => {
        started.push(n);
        if (n === 2) controller.abort();
        return n;
      },
      { signal: controller.signal },
    );
    await expect(run).rejects.toMatchObject({ code: 'cancelled' });
    expect(started).toEqual([1, 2]);
  });
});

describe('shortOfMemory', () => {
  it('tells memory failures from others', () => {
    expect(shortOfMemory(new EngineError('worker_crashed', 'x'))).toBe(true);
    expect(shortOfMemory(new EngineError('engine_stopped', 'x'))).toBe(true);
    expect(shortOfMemory(new EngineError('out_of_memory', 'x'))).toBe(true);
    expect(shortOfMemory(new EngineError('cancelled', 'x'))).toBe(false);
    expect(shortOfMemory(new EngineError('invalid_pdf', 'x'))).toBe(false);
    // An unreadable file, only with several running.
    expect(shortOfMemory(new EngineError('file_unreadable', 'x'))).toBe(false);
    expect(shortOfMemory(new EngineError('file_unreadable', 'x'), true)).toBe(true);
    expect(shortOfMemory(new EngineError('too_large', 'x'), true)).toBe(true);
    expect(shortOfMemory(new EngineError('unreadable_image', 'x'), true)).toBe(false);
  });
});

describe('slotsWithin', () => {
  it('fits the workers to the memory each needs', () => {
    expect(slotsWithin(100, 1000, 4)).toBe(4);
    expect(slotsWithin(300, 1000, 4)).toBe(3);
    expect(slotsWithin(2000, 1000, 4)).toBe(1);
  });
});

describe('inPoolOrOne', () => {
  it('runs the items not done on one worker after a shortage of memory', async () => {
    const tries: [number, number][] = [];
    let crashed = false;
    let retried = false;
    const progress: number[] = [];
    const results = await inPoolOrOne(
      [1, 2, 3, 4],
      2,
      async (n, _, slot) => {
        tries.push([n, slot]);
        await later(n === 2 ? 1 : 5);
        if (n === 2 && !crashed) {
          crashed = true;
          throw new EngineError('worker_crashed', 'x');
        }
        return n * 10;
      },
      { onProgress: (done) => progress.push(done) },
      () => {
        retried = true;
      },
    );
    expect(results).toEqual([10, 20, 30, 40]);
    expect(retried).toBe(true);
    // Item 1 was done in the pool and kept; 2, 3 and 4 ran again on slot 0.
    expect(tries.filter(([n]) => n === 1)).toHaveLength(1);
    expect(tries.slice(2).every(([, slot]) => slot === 0)).toBe(true);
    expect(progress.at(-1)).toBe(4);
  });

  it('gives other failures as they are', async () => {
    const run = inPoolOrOne(
      [1, 2],
      2,
      async () => {
        throw new EngineError('invalid_pdf', 'x');
      },
      {},
      () => {},
    );
    await expect(run).rejects.toMatchObject({ code: 'invalid_pdf' });
  });
});
