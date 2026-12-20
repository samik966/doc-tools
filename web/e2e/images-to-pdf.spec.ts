import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('makes a page per image, decoding formats PDF cannot embed', async ({ page }) => {
  await page.goto('./');
  await page.getByRole('link', { name: /Images to PDF/ }).click();
  await opened(page, 'Images to PDF');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('photo-exif6.jpg'), fixture('rgba.png'), fixture('palette.png')]);
  await expect(
    page.getByRole('list', { name: 'Selected files' }).getByRole('listitem'),
  ).toHaveCount(3);
  await page.getByRole('radio', { name: 'Fit image' }).check();
  await page.getByRole('button', { name: 'Create PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('images.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toContain('/Count 3');
  expect(text).toContain('/DCTDecode'); // JPEG kept as is
  expect(text).toContain('/SMask'); // RGBA PNG decoded in the browser, alpha kept
  expect(text).toMatch(/\/MediaBox ?\[0 0 15 30\]/); // EXIF orientation 6: portrait
});

test('explains files the browser cannot decode', async ({ page }) => {
  await page.goto('./#/images-to-pdf');
  await opened(page, 'Images to PDF');
  await page.locator('input[type=file]').setInputFiles({
    name: 'broken.png',
    mimeType: 'image/png',
    buffer: Buffer.from('not really a png'),
  });
  await page.getByRole('button', { name: 'Create PDF' }).click();
  await expect(page.getByRole('alert')).toContainText("Image 1 can't be read");
});
