import { execFileSync } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('splits by ranges into a ZIP of PDFs', async ({ page }) => {
  await page.goto('./#/split-pdf');
  await opened(page, 'Split PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await expect(page.getByText('3 pages', { exact: false })).toBeVisible();

  await page.getByRole('radio', { name: 'Page ranges' }).check();
  await page.getByLabel('Ranges, one file each').fill('1-2, 3');
  await expect(page.getByText('Creates 2 files')).toBeVisible();
  await page.getByRole('button', { name: 'Split PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('inherited-3p-split.zip');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const path = await (await download).path();
  const listing = execFileSync('unzip', ['-l', path], { encoding: 'utf8' });
  expect(listing).toContain('inherited-3p-p1-2.pdf');
  expect(listing).toContain('inherited-3p-p3.pdf');
  expect(execFileSync('unzip', ['-t', path], { encoding: 'utf8' })).toContain('No errors');
});

test('a single range downloads as a PDF', async ({ page }) => {
  await page.goto('./#/split-pdf');
  await opened(page, 'Split PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Pages per file').fill('2');
  await page.getByRole('button', { name: 'Split PDF' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-p1-2.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const file = await readFile(await (await download).path());
  expect(file.toString('latin1')).toContain('/Count 2');
});

test('flags pages that do not exist', async ({ page }) => {
  await page.goto('./#/split-pdf');
  await opened(page, 'Split PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Page ranges' }).check();
  await page.getByLabel('Ranges, one file each').fill('1-5');
  await expect(page.getByText("Page 5 doesn't exist: the file has 2 pages.")).toBeVisible();
  await expect(page.getByRole('button', { name: 'Split PDF' })).toBeDisabled();
});
