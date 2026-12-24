import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

/** Width and height from a JPEG's frame header. */
function jpegSize(jpeg: Buffer): [number, number] {
  let i = 2;
  while (i < jpeg.length) {
    const marker = jpeg[i + 1] as number;
    if (marker >= 0xc0 && marker <= 0xc2)
      return [jpeg.readUInt16BE(i + 7), jpeg.readUInt16BE(i + 5)];
    i += 2 + jpeg.readUInt16BE(i + 2);
  }
  return [0, 0];
}

test('makes a photo smaller, upright, scaled and without its hidden data', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await expect(page.getByRole('radio', { name: 'Recommended' })).toBeChecked();
  await page.locator('input[type=file]').setInputFiles(fixture('camera.jpg'));
  await page.getByRole('button', { name: 'Compress' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText(/% smaller/);
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const out = await readFile(await (await download).path());
  const original = await readFile(fixture('camera.jpg'));
  expect(out.length).toBeLessThan(original.length / 2);
  // Turned upright (orientation 6), then 2560 pixels on the longest side.
  expect(jpegSize(out)).toEqual([1600, 2560]);
  const text = out.toString('latin1');
  for (const hidden of ['Exif', 'Example Camera Co', 'Model 7']) expect(text).not.toContain(hidden);

  // The comparison moves with the arrow keys.
  const slider = page.getByRole('slider', { name: 'Compare original and compressed' });
  await slider.focus();
  await page.keyboard.press('ArrowLeft');
  await expect(slider).toHaveValue('49');
});

test('keeps an image that is already compact, without its hidden data', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.getByRole('radio', { name: 'Light' }).check();
  await page.locator('input[type=file]').setInputFiles(fixture('photo-exif6.jpg'));
  await page.getByRole('button', { name: 'Compress' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    'Already compact: kept as it was',
  );
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const out = await readFile(await (await download).path());
  // The image data is the original's, byte for byte.
  const original = await readFile(fixture('photo-exif6.jpg'));
  const scan = (b: Buffer) => b.subarray(b.indexOf(Buffer.from([0xff, 0xda])));
  expect(scan(out).equals(scan(original))).toBe(true);
  // Only the orientation stays of its Exif: still upright.
  expect(out.length).toBeLessThanOrEqual(original.length);
  const app1 = out.indexOf(Buffer.from([0xff, 0xe1]));
  expect(out.readUInt16BE(app1 + 2)).toBe(34);
});

test('gives several images as a ZIP, with a result for each', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('camera.jpg'), fixture('rgba.png'), fixture('palette.png')]);
  await page.getByText('More options').click();
  await page.getByRole('radio', { name: 'WebP' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('images.zip');
  await expect(result).toContainText(/3 images/);
  const list = page.getByRole('list', { name: 'Compressed images' });
  await expect(list.getByRole('button')).toHaveCount(3);
  await list.getByRole('button', { name: /rgba\.webp/ }).click();
  await expect(page.getByRole('img', { name: 'rgba.webp, compressed' })).toBeVisible();
});
