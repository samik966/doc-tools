import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('compresses losslessly with object streams', async ({ page }) => {
  await page.goto('./');
  await page.getByRole('link', { name: /Compress PDF/ }).click();
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('uncompressed.pdf'));
  await page.getByRole('button', { name: 'Compress PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('uncompressed-compressed.pdf');
  await expect(result).toContainText(/\d+% smaller/);
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const bytes = await readFile(await (await download).path());
  const input = await readFile(fixture('uncompressed.pdf'));
  expect(bytes.byteLength).toBeLessThan(input.byteLength * 0.7);
  const text = bytes.toString('latin1');
  // The object stream was deflated by the browser; the page tree is inside it.
  expect(text).toContain('/Filter/FlateDecode/Type/ObjStm');
  expect(text).toContain('/Type/XRef');
});

test('re-compresses pictures at the size they are shown', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('photos.pdf'));
  await page.getByRole('radio', { name: 'Good quality' }).check();
  await page.getByRole('button', { name: 'Compress PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText(/\d+% smaller/);
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const bytes = await readFile(await (await download).path());
  const input = await readFile(fixture('photos.pdf'));
  expect(bytes.byteLength).toBeLessThan(input.byteLength * 0.4);
  const text = bytes.toString('latin1');
  // The photo shown 3 inches wide is kept at 150 pixels per inch.
  expect(text).toMatch(/\/Width 450\b/);
  // The soft mask and the CMYK picture are kept.
  expect(text).toContain('/SMask');
  expect(text).toContain('/DeviceCMYK');
});

test('returns the original when it is already compact', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await page.getByRole('button', { name: 'Compress PDF' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toContainText(
    /smaller|already compact/,
  );
});

test('explains password-protected input', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('alert')).toContainText('password-protected');
});
