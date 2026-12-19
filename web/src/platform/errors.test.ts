import { describe, expect, it } from 'vitest';
import { EngineError } from './errors';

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
});
