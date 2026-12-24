/** An error from an engine: a stable `code` for logic, a `message` for people. */
export class EngineError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = 'EngineError';
  }

  /**
   * Normalise anything thrown into an EngineError.
   * WASM engines throw `Error("<code>: <message>")` (see engine/wasm/<engine>/src/lib.rs).
   */
  static from(error: unknown): EngineError {
    if (error instanceof EngineError) return error;
    // A trap: an allocation that aborted, or a panic on a damaged file.
    if (error instanceof WebAssembly.RuntimeError) {
      return new EngineError(
        'engine_stopped',
        'The engine stopped on this file. If it is large, close other tabs and try again; otherwise the file may be damaged.',
      );
    }
    // Reading a File fails once it was moved, deleted or changed on disk, and
    // in some browsers when the buffer can't be allocated.
    if (
      error instanceof DOMException &&
      (error.name === 'NotReadableError' || error.name === 'NotFoundError')
    ) {
      return new EngineError(
        'file_unreadable',
        "The file can't be read. It may have been moved or changed since you chose it: choose it again. Or the device may be short of memory: close other tabs and try again.",
      );
    }
    if (outOfMemory(error)) {
      return new EngineError(
        'out_of_memory',
        'This device ran out of memory for this file. Close other tabs or apps and try again.',
      );
    }
    const text = error instanceof Error ? error.message : String(error);
    const match = /^([a-z_]+): (.+)$/s.exec(text);
    if (match?.[1] && match[2]) return new EngineError(match[1], match[2]);
    return new EngineError('unexpected', 'Something went wrong while processing the file.');
  }
}

/** Failures that may pass on a second try: memory, a crash, a download, a file read. */
const RETRYABLE = new Set([
  'out_of_memory',
  'engine_stopped',
  'worker_crashed',
  'interrupted',
  'engine_download',
  'font_download',
  'file_unreadable',
  'unexpected',
]);

export const retryable = (error: EngineError) => RETRYABLE.has(error.code);

/** Said wherever a PDF's encryption can't be opened, as the engine says it. */
export const UNSUPPORTED_ENCRYPTION =
  "This PDF uses an encryption method that isn't supported. Open it in the app that made it and save a copy without a password.";

/** A typed array or wasm memory the browser couldn't provide. */
function outOfMemory(error: unknown): boolean {
  return error instanceof RangeError && /alloc|memory/i.test(error.message);
}
