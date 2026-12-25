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

test('watermarks in Cyrillic with an embedded font', async ({ page }) => {
  await page.goto('./#/watermark-pdf');
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Watermark text').fill('Черновик');
  await page.getByRole('button', { name: 'Add watermark' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-watermarked.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/BaseFont ?\/[A-Z]{6}\+DTGrotesk-Bold/);
  expect(text).toContain('/FontFile2');
  expect(text).not.toContain('/Helvetica');
  // Selectable text: Ч (U+0427) maps back from its glyph.
  expect(text).toMatch(/<[0-9A-F]{4}> ?<0427>/);
});

test('watermarks in Hindi, shaped, with the text kept for copying', async ({ page }) => {
  await page.goto('./#/watermark-pdf');
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Watermark text').fill('गोपनीय मसौदा');
  await page.getByRole('button', { name: 'Add watermark' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-watermarked.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/BaseFont ?\/[A-Z]{6}\+NotoSansDevanagari-Bold/);
  expect(text.match(/\/ActualText/g)).toHaveLength(2);
});

test('stamps Chinese in Noto Sans CJK, downloading only its slices', async ({ page }) => {
  await page.goto('./#/watermark-pdf');
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  const slices: string[] = [];
  page.on('request', (r) => {
    if (/\/assets\/cjk-[\w-]+\//.test(r.url())) slices.push(r.url().replace(/.*\//, ''));
  });
  await page.getByLabel('Watermark text').fill('草稿');
  await page.getByRole('button', { name: 'Add watermark' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toBeVisible();
  // 草 is U+8349, 稿 U+7A3F: one 128-codepoint slice each.
  // The shape and PDF workers each ask for them; the second is a cache hit.
  expect([...new Set(slices)].sort()).toEqual(['cjk-bold-106.woff', 'cjk-bold-f4.woff']);
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  // Two subsets, one per slice (each named by its Type0 font and CIDFont).
  const subsets = new Set(text.match(/\/BaseFont ?\/[A-Z]{6}\+NotoSansCJKsc-Bold/g));
  expect(subsets.size).toBe(2);
});

test('explains scripts the bundled fonts cannot show', async ({ page }) => {
  await page.goto('./#/watermark-pdf');
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Watermark text').fill('ረቂቅ');
  await page.getByRole('button', { name: 'Add watermark' }).click();
  await expect(page.getByRole('alert')).toContainText("can't show");
});

test('explains a Chinese character with no slice built', async ({ page }) => {
  await page.goto('./#/watermark-pdf');
  await opened(page, 'Watermark PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  // U+30000, in Extension G: Noto Sans CJK has nothing in its slice.
  await page.getByLabel('Watermark text').fill('\u{30000}');
  await page.getByRole('button', { name: 'Add watermark' }).click();
  await expect(page.getByRole('alert')).toContainText("can't show");
});
