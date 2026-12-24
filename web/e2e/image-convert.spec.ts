import { execFileSync } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import type { Page } from '@playwright/test';
import { isWideGamut } from '../src/engines/image/gamut';
import { expect, fixture, opened, test } from './fixtures';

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

/** Decode in the page (Node has no image decoders). A string, as e2e code has no DOM types. */
async function decodeInPage(
  page: Page,
  image: Buffer,
): Promise<{ width: number; height: number; corner: number[] }> {
  return page.evaluate(`(async () => {
    const bytes = Uint8Array.from(atob('${image.toString('base64')}'), (c) => c.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes]));
    const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
    context.drawImage(bitmap, 0, 0);
    const corner = [...context.getImageData(0, 0, 1, 1).data];
    return { width: bitmap.width, height: bitmap.height, corner };
  })()`);
}

test('converts several images to JPEG in a ZIP', async ({ page }) => {
  await page.goto('./#/image-convert');
  await opened(page, 'Convert Images');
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
  const { corner } = await decodeInPage(page, execFileSync('unzip', ['-p', path, 'rgba.jpg']));
  expect(corner.slice(0, 3).every((v) => v > 240)).toBe(true);
});

test('converts one image to WebP', async ({ page }) => {
  await page.goto('./#/image-convert');
  await opened(page, 'Convert Images');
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
  expect(await decodeInPage(page, webp)).toMatchObject({ width: 24, height: 16 });
});

test('keeps the wide colours of a Display P3 image', async ({ page }) => {
  await page.goto('./#/image-convert');
  await opened(page, 'Convert Images');
  // A PNG filled with the P3 green no sRGB colour reaches.
  const png = Buffer.from(
    await page.evaluate(async () => {
      const canvas = new OffscreenCanvas(32, 32);
      const c = canvas.getContext('2d', {
        colorSpace: 'display-p3',
      }) as OffscreenCanvasRenderingContext2D;
      c.fillStyle = 'color(display-p3 0 1 0)';
      c.fillRect(0, 0, 32, 32);
      const blob = await canvas.convertToBlob({ type: 'image/png' });
      return Array.from(new Uint8Array(await blob.arrayBuffer()));
    }),
  );
  await page
    .locator('input[type=file]')
    .setInputFiles({ name: 'p3.png', mimeType: 'image/png', buffer: png });
  await page.getByRole('button', { name: 'Convert' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('p3.jpg');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const jpeg = await readFile(await (await download).path());
  expect(await isWideGamut(jpeg)).toBe(true);
  const pixel: number[] = await page.evaluate(async (bytes) => {
    const bitmap = await createImageBitmap(new Blob([new Uint8Array(bytes)]));
    const c = new OffscreenCanvas(32, 32).getContext('2d', {
      colorSpace: 'display-p3',
    }) as OffscreenCanvasRenderingContext2D;
    c.drawImage(bitmap, 0, 0);
    return Array.from(c.getImageData(5, 5, 1, 1, { colorSpace: 'display-p3' }).data);
  }, Array.from(jpeg));
  // Clipped to sRGB, it would read about 117, 251, 75.
  expect(pixel[0]).toBeLessThan(30);
  expect(pixel[1]).toBeGreaterThan(240);
});

test('names an image the browser cannot read', async ({ page }) => {
  await page.goto('./#/image-convert');
  await opened(page, 'Convert Images');
  await page.locator('input[type=file]').setInputFiles({
    name: 'broken.png',
    mimeType: 'image/png',
    buffer: Buffer.from('not really a png'),
  });
  await page.getByRole('button', { name: 'Convert' }).click();
  await expect(page.getByRole('alert')).toContainText("broken.png can't be opened");
});

test('keeps a turned photo upright in PNG', async ({ page }) => {
  await page.goto('./#/image-convert');
  await opened(page, 'Convert Images');
  await page.locator('input[type=file]').setInputFiles(fixture('photo-exif6.jpg'));
  await page.getByRole('radio', { name: 'PNG' }).check();
  await page.getByRole('button', { name: 'Convert' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const png = await readFile(await (await download).path());
  // IHDR: stored 40 × 20, orientation 6 applied.
  expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([20, 40]);
});
