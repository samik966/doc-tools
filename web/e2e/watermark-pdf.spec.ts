import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('watermarks every page', async ({ page }) => {
  await page.goto('./');
  await page.getByRole('link', { name: /Watermark PDF/ }).click();
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Watermark text').fill('DRAFT');
  await page.getByRole('radio', { name: 'Strong' }).check();
  await page.getByRole('button', { name: 'Add watermark' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-watermarked.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text.match(/\(DRAFT\) Tj/g)).toHaveLength(2);
  expect(text).toMatch(/\/ca 0\.5/);
});

test('explains text the standard fonts cannot show', async ({ page }) => {
  await page.goto('./#/watermark-pdf');
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Watermark text').fill('Черновик');
  await page.getByRole('button', { name: 'Add watermark' }).click();
  await expect(page.getByRole('alert')).toContainText('Latin letters');
});
