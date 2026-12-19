import { execFileSync } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { expect, fixture, test } from './fixtures';

/** Width and height from a baseline or progressive JPEG's frame header. */
function jpegSize(jpeg: Buffer): [number, number] {
  let i = 2;
  while (i < jpeg.length) {
    const marker = jpeg[i + 1];
    if (marker === 0xc0 || marker === 0xc2)
      return [jpeg.readUInt16BE(i + 7), jpeg.readUInt16BE(i + 5)];
    i += 2 + jpeg.readUInt16BE(i + 2);
  }
  throw new Error('No frame header');
}

test('converts several images to JPEG in a ZIP', async ({ page }) => {
  await page.goto('./#/image-convert');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('photo-exif6.jpg'), fixture('rgba.png')]);
  await page.getByRole('button', { name: 'Convert' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('images.zip');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const path = await (await download).path();

  const photo = execFileSync('unzip', ['-p', path, 'photo-exif6.jpg']);
  expect(jpegSize(photo)).toEqual([20, 40]); // stored 40 × 20, EXIF orientation 6 applied
  expect(photo.includes('Exif')).toBe(false); // metadata removed

  // The top row of rgba.png is fully transparent: it must turn white, not black.
  const flat = execFileSync('unzip', ['-p', path, 'rgba.jpg']).toString('base64');
  // Decoded in the page: Node has no JPEG decoder. A string, as e2e code has no DOM types.
  const corner: number[] = await page.evaluate(`(async () => {
    const bytes = Uint8Array.from(atob('${flat}'), (c) => c.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes]));
    const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
    context.drawImage(bitmap, 0, 0);
    return [...context.getImageData(0, 0, 1, 1).data];
  })()`);
  expect(corner.slice(0, 3).every((v) => v > 240)).toBe(true);
});

test('converts one image to WebP', async ({ page }) => {
  await page.goto('./#/image-convert');
  await page.locator('input[type=file]').setInputFiles(fixture('palette.png'));
  await page.getByRole('radio', { name: 'WebP' }).check();
  await page.getByRole('button', { name: 'Convert' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('palette.webp');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const webp = await readFile(await (await download).path());
  expect([webp.subarray(0, 4).toString(), webp.subarray(8, 12).toString()]).toEqual([
    'RIFF',
    'WEBP',
  ]);
});

test('names an image the browser cannot read', async ({ page }) => {
  await page.goto('./#/image-convert');
  await page.locator('input[type=file]').setInputFiles({
    name: 'broken.png',
    mimeType: 'image/png',
    buffer: Buffer.from('not really a png'),
  });
  await page.getByRole('button', { name: 'Convert' }).click();
  await expect(page.getByRole('alert')).toContainText("broken.png can't be opened");
});
