import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

async function download(page: import('@playwright/test').Page): Promise<string> {
  const result = page.getByRole('region', { name: 'Result' });
  const event = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  return (await readFile(await (await event).path())).toString('latin1');
}

test('extracts pages in the order typed', async ({ page }) => {
  await page.goto('./');
  await page.getByRole('link', { name: /Extract or delete pages/ }).click();
  await opened(page, 'Extract or delete pages');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await page.getByLabel('Pages to keep').fill('3, 1');
  await expect(page.getByText('The new file has 2 of 3 pages.')).toBeVisible();
  await page.getByRole('button', { name: 'Extract pages' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toContainText(
    'inherited-3p-extracted.pdf',
  );
  expect(await download(page)).toContain('/Count 2');
});

test('deletes pages', async ({ page }) => {
  await page.goto('./#/extract-pages');
  await opened(page, 'Extract or delete pages');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await page.getByRole('radio', { name: 'Delete pages' }).check();
  await page.getByLabel('Pages to delete').fill('2');
  await page.getByRole('button', { name: 'Delete pages' }).click();
  expect(await download(page)).toContain('/Count 2');
});

test('switching mode does not reuse the other mode’s pages', async ({ page }) => {
  await page.goto('./#/extract-pages');
  await opened(page, 'Extract or delete pages');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await page.getByLabel('Pages to keep').fill('3, 1');
  await page.getByRole('radio', { name: 'Delete pages' }).check();
  await expect(page.getByLabel('Pages to delete')).toHaveValue('');
  await expect(page.getByRole('button', { name: 'Delete pages' })).toBeDisabled();
  await page.getByRole('radio', { name: 'Keep pages' }).check();
  await expect(page.getByLabel('Pages to keep')).toHaveValue('3, 1');
});

test('will not delete every page', async ({ page }) => {
  await page.goto('./#/extract-pages');
  await opened(page, 'Extract or delete pages');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Delete pages' }).check();
  await page.getByLabel('Pages to delete').fill('1-');
  await expect(page.getByText('That removes every page. Leave at least one.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Delete pages' })).toBeDisabled();
});
