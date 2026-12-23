import { describe, expect, it } from 'vitest';
import { missingFeatures } from './support';

describe('missingFeatures', () => {
  it('names what a browser lacks', () => {
    const scope = {
      WebAssembly: { instantiateStreaming: () => undefined },
      Worker: class {},
      createImageBitmap: () => undefined,
    } as unknown as typeof globalThis;
    expect(missingFeatures(scope)).toEqual(['OffscreenCanvas', 'CompressionStream']);
  });
});
