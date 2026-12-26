import { describe, expect, it } from 'vitest';
import { EngineError } from './errors';
import { inPool, poolSize, shortOfMemory, slotsWithin } from './pool';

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
  });
});

describe('slotsWithin', () => {
  it('fits the workers to the memory each needs', () => {
    expect(slotsWithin(100, 1000, 4)).toBe(4);
    expect(slotsWithin(300, 1000, 4)).toBe(3);
    expect(slotsWithin(2000, 1000, 4)).toBe(1);
  });
});
