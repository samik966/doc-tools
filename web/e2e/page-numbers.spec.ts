import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('numbers pages from a chosen page as real text', async ({ page }) => {
  await page.goto('./');
  await page.getByRole('link', { name: /Add page numbers/ }).click();
  await opened(page, 'Add page numbers');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await page.getByRole('radio', { name: 'Page 1 of 9' }).check();
  await page.getByLabel('Number from page').fill('2');
  await expect(page.getByText('Numbers 2 of 3 pages.')).toBeVisible();
  await page.getByRole('button', { name: 'Add page numbers' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('inherited-3p-numbered.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toContain('(Page 1 of 2) Tj');
  expect(text).toContain('(Page 2 of 2) Tj');
  expect(text).toMatch(/\/BaseFont ?\/Helvetica/);
});

test('numbers pages in a custom format in Greek', async ({ page }) => {
  await page.goto('./#/page-numbers');
  await opened(page, 'Add page numbers');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Custom' }).check();
  const custom = page.getByLabel('Custom format');
  await custom.fill('Σελίδα');
  await expect(page.getByText('Include {n} for the page number.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add page numbers' })).toBeDisabled();
  await custom.fill('Σελίδα {n} από {total}');
  await page.getByRole('button', { name: 'Add page numbers' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-numbered.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/BaseFont ?\/[A-Z]{6}\+DTGrotesk-Regular/);
  // Σ (U+03A3) maps back from its glyph.
  expect(text).toMatch(/<[0-9A-F]{4}> ?<03A3>/);
});

test('numbers pages in Arabic, shaped right to left', async ({ page }) => {
  await page.goto('./#/page-numbers');
  await opened(page, 'Add page numbers');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Custom' }).check();
  await page.getByLabel('Custom format').fill('صفحة {n} من {total}');
  await page.getByRole('button', { name: 'Add page numbers' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-numbered.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/BaseFont ?\/[A-Z]{6}\+NotoSansArabic-Regular/);
  // Liberation Sans was a candidate for the digits, but the Arabic font has them.
  expect(text).not.toContain('DTGrotesk');
  // Each page's line, in reading order, for copying.
  expect(text.match(/\/ActualText/g)).toHaveLength(2);
});

test('numbers pages in Japanese, from one CJK slice', async ({ page }) => {
  await page.goto('./#/page-numbers');
  await opened(page, 'Add page numbers');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Custom' }).check();
  await page.getByLabel('Custom format').fill('{n} ページ');
  await page.getByRole('button', { name: 'Add page numbers' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-numbered.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/BaseFont ?\/[A-Z]{6}\+NotoSansCJKsc-Regular/);
  // Noto Sans CJK's slices have no Latin digits: they come from Liberation Sans.
  expect(text).toMatch(/\/BaseFont ?\/[A-Z]{6}\+DTGrotesk\b/);
  expect(text.match(/\/ActualText/g)).toHaveLength(2);
});

test('keeps Helvetica for custom text it can show', async ({ page }) => {
  await page.goto('./#/page-numbers');
  await opened(page, 'Add page numbers');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Custom' }).check();
  await page.getByLabel('Custom format').fill('Página {n}');
  await page.getByRole('button', { name: 'Add page numbers' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/BaseFont ?\/Helvetica/);
  expect(text).not.toContain('DTGrotesk');
});

test('flags a start page past the end', async ({ page }) => {
  await page.goto('./#/page-numbers');
  await opened(page, 'Add page numbers');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Number from page').fill('3');
  await expect(page.getByText('The file has 2 pages.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add page numbers' })).toBeDisabled();
});
