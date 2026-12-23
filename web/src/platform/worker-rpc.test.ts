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
    await expect(client.call('work', [], [], (d, t) => seen.push([d, t]))).resolves.toBe('done');
    expect(seen).toEqual([
      [1, 2],
      [2, 2],
    ]);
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
