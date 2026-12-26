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
 * - A worker function can report progress: it receives a `Progress` callback
 *   after the call's arguments (so worker functions take no optional
 *   parameters), and the caller passes `onProgress` to `call`.
 * - A call given an aborted `signal` ends its worker, the only way to stop
 *   WebAssembly mid-run: it rejects with `cancelled`, and any other call on
 *   that worker with `interrupted`, which may be tried again.
 */
import { EngineError } from './errors';

type AnyFn = (...args: never[]) => unknown;

/** Reports how much of a call is done, e.g. pages rendered out of all pages. */
export type Progress = (done: number, total: number) => void;
export type WorkerApi = Record<string, AnyFn>;

/** How a caller follows a call: its progress, and a signal that stops it. */
export interface CallOptions {
  onProgress?: Progress | undefined;
  signal?: AbortSignal | undefined;
}

/** The error a stopped call rejects with. */
const cancelled = () => new EngineError('cancelled', 'Stopped.');

interface Request {
  id: number;
  method: string;
  args: unknown[];
}

type Response =
  | { id: number; progress: [done: number, total: number] }
  | { id: number; ok: true; value: unknown; release: boolean; spent: boolean }
  | {
      id: number;
      ok: false;
      code: string;
      message: string;
      fatal: boolean;
      release: boolean;
      spent: boolean;
    };

/**
 * Above this much wasm memory a worker asks to be ended once idle: wasm
 * memory never shrinks, so only a fresh worker gives it back.
 */
const RELEASE_BYTES = 128 * 1024 * 1024;

export interface ExposeOptions {
  /**
   * The engine's wasm memory, to give back after a large call; `undefined`
   * before it loads, or while the worker keeps state between calls.
   */
  memory?: () => WebAssembly.Memory | undefined;
  /**
   * Whether the worker's state can't be trusted any more (a module that
   * trapped and was given up on): it is ended after this call, kept or not.
   */
  spent?: () => boolean;
}

/** Worker side. Call once at the top of the worker module. */
export function exposeWorker(api: WorkerApi, { memory, spent }: ExposeOptions = {}): void {
  const isSpent = () => spent?.() ?? false;
  const release = () => (memory?.()?.buffer.byteLength ?? 0) > RELEASE_BYTES;
  self.onmessage = async (event: MessageEvent<Request>) => {
    const { id, method, args } = event.data;
    try {
      const fn = api[method] as ((...a: unknown[]) => unknown) | undefined;
      if (!fn) throw new EngineError('unknown_method', `Unknown method: ${method}`);
      const progress: Progress = (done, total) =>
        self.postMessage({ id, progress: [done, total] } satisfies Response);
      const value = await fn(...args, progress);
      const transfer = transferables(value);
      self.postMessage(
        { id, ok: true, value, release: release(), spent: isSpent() } satisfies Response,
        { transfer },
      );
    } catch (error) {
      const e = EngineError.from(error);
      const fatal = error instanceof WebAssembly.RuntimeError;
      self.postMessage({
        id,
        ok: false,
        code: e.code,
        message: e.message,
        fatal,
        release: release(),
        spent: isSpent(),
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

/** A worker function's arguments without its trailing `Progress`: the caller passes `onProgress` instead. */
export type CallArgs<F extends AnyFn> =
  Required<Parameters<F>> extends [...infer Rest, infer Last]
    ? [NonNullable<Last>] extends [Progress]
      ? Rest
      : Parameters<F>
    : Parameters<F>;

/** A call's options as an engine client gives them. */
export interface ClientCallOptions extends CallOptions {
  /**
   * More calls follow at once (a batch's items): the worker isn't ended for
   * its memory after this one; `release` does it once the batch is over.
   */
  keep?: boolean;
}

export interface WorkerClient<T extends WorkerApi> {
  call<K extends keyof T & string>(
    method: K,
    args: CallArgs<T[K]>,
    transfer?: Transferable[],
    options?: ClientCallOptions,
  ): Promise<Awaited<ReturnType<T[K]>>>;
  /** End the worker if a call kept it asked to give back its memory, and none is pending. */
  release(): void;
  /** Whether a worker is running: false before the first call and once it was ended. */
  alive(): boolean;
  /** End the worker now, giving back all its memory, if no call is pending. */
  end(): void;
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
  /** A kept call's worker asked to give back its memory. */
  let owed = false;
  const pending = new Map<
    number,
    {
      resolve: (v: unknown) => void;
      reject: (e: Error) => void;
      onProgress?: Progress | undefined;
      keep?: boolean | undefined;
    }
  >();

  /** Fail every pending call and start a fresh worker on the next one. */
  const discard = (
    w: Worker,
    error = () =>
      new EngineError(
        'worker_crashed',
        'The engine stopped unexpectedly, perhaps short of memory. Close other tabs and try again.',
      ),
  ) => {
    for (const entry of pending.values()) entry.reject(error());
    pending.clear();
    w.terminate();
    if (worker === w) {
      worker = undefined;
      owed = false;
    }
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
      if ('progress' in res) {
        entry.onProgress?.(...res.progress);
        return;
      }
      pending.delete(res.id);
      if (res.ok) entry.resolve(res.value);
      else entry.reject(new EngineError(res.code, res.message));
      // A fatal error, or a worker holding a large peak's memory, is ended:
      // the next call starts a fresh one.
      if (res.release && entry.keep) owed = true;
      const ended = (!res.ok && res.fatal) || (res.spent && pending.size === 0);
      if (ended || (res.release && !entry.keep && pending.size === 0)) discard(w);
      else settled(w);
    };
    w.onerror = (event) => {
      event.preventDefault();
      discard(w);
    };
    return w;
  };

  return {
    release() {
      if (worker && owed && pending.size === 0) discard(worker);
    },
    alive: () => worker !== undefined,
    end() {
      if (worker && pending.size === 0) discard(worker);
    },
    call(method, args, transfer = [], { onProgress, signal, keep } = {}) {
      if (signal?.aborted) return Promise.reject(cancelled());
      clearTimeout(idleTimer);
      worker ??= start();
      const id = nextId++;
      const w = worker;
      return new Promise((resolve, reject) => {
        const stop = () => {
          const entry = pending.get(id);
          if (!entry) return;
          pending.delete(id);
          entry.reject(cancelled());
          discard(w, () => new EngineError('interrupted', 'The engine was stopped. Try again.'));
        };
        signal?.addEventListener('abort', stop, { once: true });
        const done =
          <V>(settle: (v: V) => void) =>
          (v: V) => {
            signal?.removeEventListener('abort', stop);
            settle(v);
          };
        pending.set(id, {
          resolve: done(resolve as (v: unknown) => void),
          reject: done(reject),
          onProgress,
          keep,
        });
        w.postMessage({ id, method, args } satisfies Request, { transfer });
      });
    },
  };
}
