import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('merges two PDFs in the chosen order', async ({ page }) => {
  await page.goto('./');
  await page
    .getByRole('region', { name: 'All tools' })
    .getByRole('link', { name: /Merge PDF/ })
    .click();
  await opened(page, 'Merge PDF');

  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('text-2p.pdf'), fixture('inherited-3p.pdf')]);
  await expect(
    page.getByRole('list', { name: 'Selected files' }).getByRole('listitem'),
  ).toHaveCount(2);

  // Reorder: move the second file up.
  await page.getByRole('button', { name: 'Move inherited-3p.pdf up' }).click();
  await expect(page.getByRole('listitem').first()).toContainText('inherited-3p.pdf');

  await page.getByRole('button', { name: 'Merge PDFs' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('merged.pdf');

  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const file = await readFile(await (await download).path());
  expect(file.subarray(0, 5).toString()).toBe('%PDF-');
  expect(file.toString('latin1')).toContain('/Count 5');
});

test("keeps each file's bookmarks", async ({ page }) => {
  await page.goto('./#/merge-pdf');
  await opened(page, 'Merge PDF');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('headers.pdf'), fixture('lists.pdf')]);
  await page.getByRole('button', { name: 'Merge PDFs' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('merged.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  // One outline, with both files' bookmarks: 10 from headers.pdf, 9 from lists.pdf.
  expect(text.match(/\/Type\s*\/Outlines/g)).toHaveLength(1);
  expect(text.match(/\/Title\s*[(<]/g)?.length).toBe(19);
});
