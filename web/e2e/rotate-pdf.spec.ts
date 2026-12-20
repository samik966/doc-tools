import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('rotates selected pages', async ({ page }) => {
  await page.goto('./');
  await page.getByRole('link', { name: /Rotate PDF/ }).click();
  await opened(page, 'Rotate PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Some pages' }).check();
  await page.getByLabel('Pages to turn').fill('2');
  await page.getByRole('radio', { name: '180°' }).check();
  await expect(page.getByText('Turns 1 of 2 pages.')).toBeVisible();
  await page.getByRole('button', { name: 'Rotate PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-rotated.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text.match(/\/Rotate 0/g)).toHaveLength(1);
  expect(text.match(/\/Rotate 180/g)).toHaveLength(1);
});

test('explains password-protected input', async ({ page }) => {
  await page.goto('./#/rotate-pdf');
  await opened(page, 'Rotate PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('alert')).toContainText('password-protected');
});
