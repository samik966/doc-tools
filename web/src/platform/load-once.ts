import { EngineError } from './errors';

/**
 * An engine's loader that runs once: `init` fetches and compiles the wasm.
 * A failed download is reported as such and tried again on the next call,
 * so the tool works once the connection is back (ADR 0011).
 */
export function loadOnce<T>(init: () => Promise<T>): (() => Promise<T>) & {
  /** The loaded value, once loading has finished. */
  loaded: () => T | undefined;
} {
  let ready: Promise<T> | undefined;
  let value: T | undefined;
  const load = () =>
    (ready ??= init()
      .then((v) => {
        value = v;
        return v;
      })
      .catch((error: unknown) => {
        ready = undefined;
        // fetch() rejects with a TypeError when the network fails.
        if (!(error instanceof TypeError)) throw error;
        throw new EngineError(
          'engine_download',
          "This tool isn't stored on this device yet and couldn't be downloaded. Connect to the internet and try again.",
        );
      }));
  return Object.assign(load, { loaded: () => value });
}
