import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('protects with a password, then unlocks', async ({ page }) => {
  await page.goto('./#/protect-pdf');
  await opened(page, 'Protect PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByLabel('Password to open').fill('open sesame');
  await page.getByLabel('Repeat password').fill('open sesame');
  await page.getByRole('button', { name: 'Protect' }).click();

  let result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('text-2p-protected.pdf');
  let download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const protectedPdf = await readFile(await (await download).path());
  const encrypted = protectedPdf.toString('latin1');
  expect(encrypted.startsWith('%PDF-2.0')).toBe(true);
  expect(encrypted).toMatch(/\/Encrypt \d+ 0 R/);
  expect(encrypted).toMatch(/\/V 5/);

  await page.goto('./#/unlock-pdf');
  await opened(page, 'Unlock PDF');
  await page.locator('input[type=file]').setInputFiles({
    name: 'secret.pdf',
    mimeType: 'application/pdf',
    buffer: protectedPdf,
  });
  const password = page.getByLabel('Password', { exact: true });
  await password.fill('wrong');
  await page.getByRole('button', { name: 'Unlock' }).click();
  await expect(page.getByRole('alert')).toContainText('incorrect');

  await password.fill('open sesame');
  await password.press('Enter');
  result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('secret-unlocked.pdf');
  download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const plain = (await readFile(await (await download).path())).toString('latin1');
  expect(plain).not.toContain('/Encrypt');
  expect(plain).toMatch(/\/Count 2/);
});

test('unlocks an older file with the password as typed', async ({ page }) => {
  await page.goto('./#/unlock-pdf');
  await opened(page, 'Unlock PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-legacy.pdf'));
  // NFKC turns µ into μ, which the file's PDFDocEncoding password can't hold.
  await page.getByLabel('Password', { exact: true }).fill('5µm');
  await page.getByRole('button', { name: 'Unlock' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toContainText(
    'encrypted-legacy-unlocked.pdf',
  );
});

test('removes permission limits without a password', async ({ page }) => {
  await page.goto('./#/unlock-pdf');
  await opened(page, 'Unlock PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-owner.pdf'));
  await page.getByRole('button', { name: 'Remove limits' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toContainText(
    'encrypted-owner-unlocked.pdf',
  );
});

test('says when a file has nothing to unlock', async ({ page }) => {
  await page.goto('./#/unlock-pdf');
  await opened(page, 'Unlock PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await expect(page.getByText("This PDF isn't protected.")).toBeVisible();
  await expect(page.getByRole('button', { name: 'Unlock' })).toBeDisabled();
});

test('limits permissions behind an owner password', async ({ page }) => {
  await page.goto('./#/protect-pdf');
  await opened(page, 'Protect PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await page.getByRole('radio', { name: 'Print only' }).check();
  await page.getByLabel('Owner password').fill('owner');
  await page.getByRole('button', { name: 'Protect' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toMatch(/\/P -1340/);
});

test('protects and unlocks large streams byte for byte', async ({ page }) => {
  // Its pictures are over the size the engine leaves to Web Crypto.
  const source = await readFile(fixture('photos.pdf'));
  const streams = [...source.toString('latin1').matchAll(/(?<!end)stream\r?\n/g)].map((m) => {
    const start = (m.index ?? 0) + m[0].length;
    return source.subarray(start, source.indexOf('endstream', start));
  });
  const picture = streams.reduce((a, b) => (b.length > a.length ? b : a)).subarray(0, 4096);
  expect(picture.length).toBe(4096);

  await page.goto('./#/protect-pdf');
  await opened(page, 'Protect PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('photos.pdf'));
  await page.getByLabel('Password to open').fill('pw');
  await page.getByLabel('Repeat password').fill('pw');
  await page.getByRole('button', { name: 'Protect' }).click();
  let result = page.getByRole('region', { name: 'Result' });
  let download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const protectedPdf = await readFile(await (await download).path());
  expect(protectedPdf.includes(picture)).toBe(false);

  await page.goto('./#/unlock-pdf');
  await opened(page, 'Unlock PDF');
  await page.locator('input[type=file]').setInputFiles({
    name: 'photos.pdf',
    mimeType: 'application/pdf',
    buffer: protectedPdf,
  });
  await page.getByLabel('Password', { exact: true }).fill('pw');
  await page.getByRole('button', { name: 'Unlock' }).click();
  result = page.getByRole('region', { name: 'Result' });
  download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const plain = await readFile(await (await download).path());
  expect(plain.includes(picture)).toBe(true);
});
