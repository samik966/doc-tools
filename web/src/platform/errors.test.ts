import { describe, expect, it } from 'vitest';
import { EngineError, retryable } from './errors';

describe('EngineError.from', () => {
  it('parses the engine "code: message" contract', () => {
    const e = EngineError.from(new Error('password_required: File 2 is password-protected.'));
    expect(e.code).toBe('password_required');
    expect(e.message).toBe('File 2 is password-protected.');
  });

  it('keeps an EngineError as is', () => {
    const original = new EngineError('x', 'y');
    expect(EngineError.from(original)).toBe(original);
  });

  it('hides unknown internals behind a friendly message', () => {
    const e = EngineError.from(new TypeError('undefined is not a function'));
    expect(e.code).toBe('unexpected');
    expect(e.message).not.toContain('undefined');
  });

  it('asks to choose a file again once it can no longer be read', () => {
    for (const name of ['NotReadableError', 'NotFoundError']) {
      expect(EngineError.from(new DOMException('', name)).code).toBe('file_unreadable');
    }
  });

  it('marks what a second try may fix', () => {
    expect(retryable(new EngineError('out_of_memory', ''))).toBe(true);
    expect(retryable(new EngineError('file_unreadable', ''))).toBe(true);
    expect(retryable(new EngineError('password_required', ''))).toBe(false);
  });

  it('reports a failed allocation as running out of memory', () => {
    for (const error of [
      new RangeError('Array buffer allocation failed'),
      new RangeError('WebAssembly.Memory.grow(): Maximum memory size exceeded'),
    ]) {
      expect(EngineError.from(error).code).toBe('out_of_memory');
    }
    expect(EngineError.from(new RangeError('Maximum call stack size exceeded')).code).toBe(
      'unexpected',
    );
    // A trap may be memory or a damaged file: the message names both.
    expect(EngineError.from(new WebAssembly.RuntimeError('unreachable')).code).toBe(
      'engine_stopped',
    );
  });
});
