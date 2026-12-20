import { execFileSync } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('saves every page as a PNG in a ZIP', async ({ page }) => {
  await page.goto('./#/pdf-to-image');
  await opened(page, 'PDF to Image');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  // 300 × 200 pt turned 90°, at 150 dpi.
  await expect(page.getByText('Saves 3 images, 416 × 625 pixels')).toBeVisible();
  await page.getByRole('button', { name: 'Convert to images' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('inherited-3p-images.zip');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const path = await (await download).path();
  const listing = execFileSync('unzip', ['-l', path], { encoding: 'utf8' });
  for (const n of [1, 2, 3]) expect(listing).toContain(`inherited-3p-${n}.png`);
  const png = execFileSync('unzip', ['-p', path, 'inherited-3p-2.png']);
  expect(png.subarray(1, 4).toString()).toBe('PNG');
  // IHDR width and height, big-endian.
  expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([416, 625]);
});

test('saves one chosen page as a JPEG', async ({ page }) => {
  await page.goto('./#/pdf-to-image');
  await opened(page, 'PDF to Image');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'JPEG' }).check();
  await page.getByRole('radio', { name: /Screen/ }).check();
  await page.getByRole('radio', { name: 'Choose pages' }).check();
  await page.getByLabel('Pages to save').fill('2');
  await expect(page.getByText('Saves 1 image')).toBeVisible();
  await page.getByRole('button', { name: 'Convert to images' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-2.jpg');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const jpeg = await readFile(await (await download).path());
  expect([...jpeg.subarray(0, 3)]).toEqual([0xff, 0xd8, 0xff]);
});

test('explains password-protected files', async ({ page }) => {
  await page.goto('./#/pdf-to-image');
  await opened(page, 'PDF to Image');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('alert')).toContainText('password-protected');
});
