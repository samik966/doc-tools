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
    const text = error instanceof Error ? error.message : String(error);
    const match = /^([a-z_]+): (.+)$/s.exec(text);
    if (match?.[1] && match[2]) return new EngineError(match[1], match[2]);
    return new EngineError('unexpected', 'Something went wrong while processing the file.');
  }
}
