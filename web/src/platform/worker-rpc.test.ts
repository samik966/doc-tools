import { describe, expect, it, vi } from 'vitest';
import { type CallArgs, createWorkerClient, type Progress } from './worker-rpc';

/** A stand-in worker that answers each request with `reply(id)`. */
class FakeWorker {
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: ((event: ErrorEvent) => void) | null = null;
  terminated = false;
  constructor(private reply: (id: number) => object) {}
  postMessage({ id }: { id: number }) {
    queueMicrotask(() => this.onmessage?.({ data: { id, ...this.reply(id) } } as MessageEvent));
  }
  terminate() {
    this.terminated = true;
  }
}

describe('createWorkerClient', () => {
  it('replaces the worker after a fatal error, not after an ordinary one', async () => {
    const spawned: FakeWorker[] = [];
    const replies = [
      { ok: false, code: 'invalid_pdf', message: 'Bad file.', fatal: false },
      { ok: false, code: 'unexpected', message: 'Trap.', fatal: true },
      { ok: true, value: 3 },
    ];
    let n = 0;
    const client = createWorkerClient<{ count: () => number }>(() => {
      const w = new FakeWorker(() => replies[n++] as object);
      spawned.push(w);
      return w as unknown as Worker;
    });

    await expect(client.call('count', [])).rejects.toMatchObject({ code: 'invalid_pdf' });
    expect(spawned).toHaveLength(1);
    await expect(client.call('count', [])).rejects.toMatchObject({ code: 'unexpected' });
    expect(spawned[0]?.terminated).toBe(true);
    await expect(client.call('count', [])).resolves.toBe(3);
    expect(spawned).toHaveLength(2);
  });

  it('ends a worker that asks to release its memory, keeping the result', async () => {
    const spawned: FakeWorker[] = [];
    const client = createWorkerClient<{ count: () => number }>(() => {
      const w = new FakeWorker(() => ({ ok: true, value: 7, release: true }));
      spawned.push(w);
      return w as unknown as Worker;
    });

    await expect(client.call('count', [])).resolves.toBe(7);
    expect(spawned[0]?.terminated).toBe(true);
    await expect(client.call('count', [])).resolves.toBe(7);
    expect(spawned).toHaveLength(2);
  });

  it('ends a spent worker after its call, even a kept one', async () => {
    const spawned: FakeWorker[] = [];
    const client = createWorkerClient<{ count: () => number }>(() => {
      const w = new FakeWorker(() => ({ ok: true, value: 7, release: false, spent: true }));
      spawned.push(w);
      return w as unknown as Worker;
    });

    await expect(client.call('count', [], [], { keep: true })).resolves.toBe(7);
    expect(spawned[0]?.terminated).toBe(true);
  });

  it("keeps a batch's worker asking to release, until the batch releases it", async () => {
    const spawned: FakeWorker[] = [];
    const client = createWorkerClient<{ count: () => number }>(() => {
      const w = new FakeWorker(() => ({ ok: true, value: 7, release: true }));
      spawned.push(w);
      return w as unknown as Worker;
    });

    await client.call('count', [], [], { keep: true });
    await client.call('count', [], [], { keep: true });
    expect(spawned).toHaveLength(1);
    expect(spawned[0]?.terminated).toBe(false);
    expect(client.alive()).toBe(true);
    client.release();
    expect(spawned[0]?.terminated).toBe(true);
    expect(client.alive()).toBe(false);
    await client.call('count', []);
    client.end();
    expect(spawned[1]?.terminated).toBe(true);
  });

  it('also ends a worker that failed holding a large job memory', async () => {
    const spawned: FakeWorker[] = [];
    const client = createWorkerClient<{ count: () => number }>(() => {
      const w = new FakeWorker(() => ({
        ok: false,
        code: 'invalid_pdf',
        message: 'Bad file.',
        fatal: false,
        release: true,
      }));
      spawned.push(w);
      return w as unknown as Worker;
    });

    await expect(client.call('count', [])).rejects.toMatchObject({ code: 'invalid_pdf' });
    expect(spawned[0]?.terminated).toBe(true);
  });

  it('terminates an idle worker and starts a new one on the next call', async () => {
    vi.useFakeTimers();
    try {
      const spawned: FakeWorker[] = [];
      const client = createWorkerClient<{ count: () => number }>(
        () => {
          const w = new FakeWorker(() => ({ ok: true, value: 1 }));
          spawned.push(w);
          return w as unknown as Worker;
        },
        { idleMs: 1000 },
      );

      await client.call('count', []);
      vi.advanceTimersByTime(999);
      await client.call('count', []);
      vi.advanceTimersByTime(999);
      expect(spawned[0]?.terminated).toBe(false);
      vi.advanceTimersByTime(1);
      expect(spawned[0]?.terminated).toBe(true);
      await client.call('count', []);
      expect(spawned).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it('passes progress to the caller before the result', async () => {
    const worker = {
      onmessage: null as ((event: MessageEvent) => void) | null,
      onerror: null,
      terminate() {},
      postMessage({ id }: { id: number }) {
        const send = (data: object) => this.onmessage?.({ data: { id, ...data } } as MessageEvent);
        queueMicrotask(() => {
          send({ progress: [1, 2] });
          send({ progress: [2, 2] });
          send({ ok: true, value: 'done' });
        });
      },
    };
    const client = createWorkerClient<{ work: () => string }>(() => worker as unknown as Worker);
    const seen: [number, number][] = [];
    await expect(
      client.call('work', [], [], { onProgress: (d, t) => seen.push([d, t]) }),
    ).resolves.toBe('done');
    expect(seen).toEqual([
      [1, 2],
      [2, 2],
    ]);
  });
  it('ends the worker when a call is stopped, and starts a fresh one after', async () => {
    const spawned: { terminated: boolean; reply: boolean }[] = [];
    const client = createWorkerClient<{ work: () => string; other: () => string }>(() => {
      const w = {
        onmessage: null as ((event: MessageEvent) => void) | null,
        onerror: null,
        terminated: false,
        reply: spawned.length > 0,
        terminate() {
          this.terminated = true;
        },
        postMessage({ id }: { id: number }) {
          // The first worker never answers: a long job.
          if (this.reply)
            queueMicrotask(() =>
              this.onmessage?.({ data: { id, ok: true, value: 'done' } } as MessageEvent),
            );
        },
      };
      spawned.push(w);
      return w as unknown as Worker;
    });
    const abort = new AbortController();
    const work = client.call('work', [], [], { signal: abort.signal });
    const other = client.call('other', []);
    abort.abort();
    await expect(work).rejects.toMatchObject({ code: 'cancelled' });
    await expect(other).rejects.toMatchObject({ code: 'interrupted' });
    expect(spawned[0]?.terminated).toBe(true);
    await expect(client.call('work', [])).resolves.toBe('done');
    expect(spawned).toHaveLength(2);
  });

  it('refuses a call whose signal is already aborted, without a worker', async () => {
    let spawned = 0;
    const client = createWorkerClient<{ work: () => string }>(() => {
      spawned++;
      return {} as Worker;
    });
    await expect(
      client.call('work', [], [], { signal: AbortSignal.abort() }),
    ).rejects.toMatchObject({ code: 'cancelled' });
    expect(spawned).toBe(0);
  });
});

describe('CallArgs', () => {
  it('leaves out the trailing Progress, which the caller passes as onProgress', () => {
    const withProgress: CallArgs<(a: string, b: number, progress?: Progress) => void> = ['a', 1];
    const without: CallArgs<(a: string) => void> = ['a'];
    // @ts-expect-error Progress is not passed in the arguments.
    const extra: CallArgs<(a: string, progress?: Progress) => void> = ['a', () => {}];
    expect([withProgress, without, extra]).toHaveLength(3);
  });
});
