import { describe, expect, it } from 'vitest';
import { loadOnce } from './load-once';

describe('loadOnce', () => {
  it('loads once, and again after a failed download', async () => {
    let calls = 0;
    const load = loadOnce(async () => {
      calls++;
      if (calls === 1) throw new TypeError('Failed to fetch');
    });
    await expect(load()).rejects.toMatchObject({ code: 'engine_download' });
    await load();
    await load();
    expect(calls).toBe(2);
  });

  it('passes other failures through', async () => {
    const error = new WebAssembly.CompileError('bad module');
    await expect(loadOnce(() => Promise.reject(error))()).rejects.toBe(error);
  });
});
