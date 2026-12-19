/**
 * Minimal typed request/response over postMessage.
 *
 * - The worker side exposes an object of async functions with `exposeWorker`.
 * - The main side calls them through `createWorkerClient`, passing a transfer
 *   list so large buffers move between threads without copying.
 * - Uint8Array and ImageBitmap results, also directly inside a result object,
 *   are transferred back automatically.
 * - Errors arrive as `EngineError` with a stable `code` and a user-facing message.
 * - A WebAssembly trap (a panic in the engine) leaves its instance unusable:
 *   the worker is replaced before the next call.
 * - With `idleMs`, a worker with no call in flight is terminated after that
 *   long: a WebAssembly memory never shrinks, so this returns it to the system.
 */
import { EngineError } from './errors';

type AnyFn = (...args: never[]) => unknown;
export type WorkerApi = Record<string, AnyFn>;

interface Request {
  id: number;
  method: string;
  args: unknown[];
}

type Response =
  | { id: number; ok: true; value: unknown }
  | { id: number; ok: false; code: string; message: string; fatal: boolean };

/** Worker side. Call once at the top of the worker module. */
export function exposeWorker(api: WorkerApi): void {
  self.onmessage = async (event: MessageEvent<Request>) => {
    const { id, method, args } = event.data;
    try {
      const fn = api[method] as ((...a: unknown[]) => unknown) | undefined;
      if (!fn) throw new EngineError('unknown_method', `Unknown method: ${method}`);
      const value = await fn(...args);
      const transfer = transferables(value);
      self.postMessage({ id, ok: true, value } satisfies Response, { transfer });
    } catch (error) {
      const e = EngineError.from(error);
      const fatal = error instanceof WebAssembly.RuntimeError;
      self.postMessage({
        id,
        ok: false,
        code: e.code,
        message: e.message,
        fatal,
      } satisfies Response);
    }
  };
}

/** Transferables of a result: the value itself, or the direct values of a plain object. */
function transferables(value: unknown): Transferable[] {
  const own = (v: unknown): Transferable | undefined =>
    v instanceof Uint8Array
      ? (v.buffer as ArrayBuffer)
      : typeof ImageBitmap !== 'undefined' && v instanceof ImageBitmap
        ? v
        : undefined;
  const values = own(value) || typeof value !== 'object' || !value ? [value] : Object.values(value);
  return [...new Set(values.map(own).filter((t) => t !== undefined))];
}

export interface WorkerClient<T extends WorkerApi> {
  call<K extends keyof T & string>(
    method: K,
    args: Parameters<T[K]>,
    transfer?: Transferable[],
  ): Promise<Awaited<ReturnType<T[K]>>>;
}

export interface WorkerClientOptions {
  /** Terminate the worker after this many milliseconds without a call in flight. */
  idleMs?: number;
}

/** Main-thread side. Creates the worker lazily on the first call. */
export function createWorkerClient<T extends WorkerApi>(
  spawn: () => Worker,
  { idleMs }: WorkerClientOptions = {},
): WorkerClient<T> {
  let worker: Worker | undefined;
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  let nextId = 0;
  const pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();

  /** Fail every pending call and start a fresh worker on the next one. */
  const discard = (w: Worker) => {
    for (const entry of pending.values()) {
      entry.reject(
        new EngineError('worker_crashed', 'The engine stopped unexpectedly. Please try again.'),
      );
    }
    pending.clear();
    w.terminate();
    if (worker === w) worker = undefined;
  };

  /** Arm the idle timer once the last pending call settles. */
  const settled = (w: Worker) => {
    if (idleMs === undefined || pending.size > 0) return;
    idleTimer = setTimeout(() => {
      if (worker === w && pending.size === 0) discard(w);
    }, idleMs);
  };

  const start = (): Worker => {
    const w = spawn();
    w.onmessage = (event: MessageEvent<Response>) => {
      const res = event.data;
      const entry = pending.get(res.id);
      if (!entry) return;
      pending.delete(res.id);
      if (res.ok) entry.resolve(res.value);
      else entry.reject(new EngineError(res.code, res.message));
      if (!res.ok && res.fatal) discard(w);
      else settled(w);
    };
    w.onerror = (event) => {
      event.preventDefault();
      discard(w);
    };
    return w;
  };

  return {
    call(method, args, transfer = []) {
      clearTimeout(idleTimer);
      worker ??= start();
      const id = nextId++;
      const w = worker;
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve: resolve as (v: unknown) => void, reject });
        w.postMessage({ id, method, args } satisfies Request, { transfer });
      });
    },
  };
}
