import { describe, expect, it } from 'vitest';
import { EngineError } from '@/platform/errors';
import { compressResult } from './client';
import type { Compressed } from './worker';

const file = (name: string) => new File(['x'], name);
const image = (format: Compressed['format']): Compressed => ({
  data: new Blob(['y']),
  mime: `image/${format}`,
  format,
  before: 10,
  after: 5,
  width: 1,
  height: 1,
  kept: false,
});
const zip = async () => new Blob(['zip']);

describe('compressResult', () => {
  it('names each image by its format, lists failures by name, and zips several', async () => {
    const files = [file('a.png'), file('b.jpg'), file('c.heic')];
    const result = await compressResult(
      files,
      [image('webp'), new EngineError('decode', "can't be opened."), image('jpeg')],
      zip,
    );
    expect(result.images.map((i) => [i.name, i.index])).toEqual([
      ['a.webp', 0],
      ['c.jpg', 2],
    ]);
    expect(result.failed).toEqual([{ name: 'b.jpg', message: "b.jpg: can't be opened." }]);
    expect(result.zip).toBeDefined();
  });

  it('gives one image without a ZIP, and fails when none could be made smaller', async () => {
    const one = await compressResult([file('a.jpg')], [image('jpeg')], zip);
    expect(one.zip).toBeUndefined();
    await expect(
      compressResult([file('a.jpg')], [new EngineError('decode', 'a.jpg is damaged.')], zip),
    ).rejects.toMatchObject({ message: 'a.jpg is damaged.' });
    await expect(
      compressResult(
        [file('a.jpg'), file('b.jpg')],
        [new EngineError('decode', 'bad.'), new EngineError('decode', 'bad.')],
        zip,
      ),
    ).rejects.toMatchObject({ message: /^None of the images/ });
  });
});
