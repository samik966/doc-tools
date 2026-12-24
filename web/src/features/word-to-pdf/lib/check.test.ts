import { describe, expect, it } from 'vitest';
import { checkDocx } from './check';

const file = (bytes: number[]) => new File([new Uint8Array(bytes)], 'a.docx');

describe('checkDocx', () => {
  it('accepts a ZIP package', async () => {
    await expect(checkDocx(file([0x50, 0x4b, 0x03, 0x04, 0, 0]))).resolves.toBeUndefined();
  });
  it('names an old or locked Word file', async () => {
    await expect(
      checkDocx(file([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1])),
    ).rejects.toMatchObject({ code: 'legacy_doc' });
  });
  it('refuses anything else', async () => {
    await expect(checkDocx(file([0x25, 0x50, 0x44, 0x46]))).rejects.toMatchObject({
      code: 'bad_docx',
    });
  });
});
