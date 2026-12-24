import { truncate, writeFile } from 'node:fs/promises';
import { expect, fixture, test } from './fixtures';

test('offers the tools for a picked PDF and opens one with the file loaded', async ({ page }) => {
  await page.goto('./');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));

  const offered = page.getByRole('heading', { name: 'What do you want to do?' }).locator('..');
  await expect(offered.getByRole('link', { name: /Rotate PDF/ })).toBeVisible();
  await expect(offered.getByRole('link', { name: /Images to PDF/ })).toHaveCount(0);

  await offered.getByRole('link', { name: /Rotate PDF/ }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Rotate PDF');
  await expect(page.getByText('text-2p.pdf')).toBeVisible();
  await page.getByRole('radio', { name: 'Some pages' }).check();
  await page.getByLabel('Pages to turn').fill('2');
  await expect(page.getByText('Turns 1 of 2 pages.')).toBeVisible();
});

test('offers only Unlock for a password-protected PDF', async ({ page }) => {
  await page.goto('./');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));

  await expect(page.getByText('This PDF needs its password.')).toBeVisible();
  const offered = page.getByRole('heading', { name: 'What do you want to do?' }).locator('..');
  await expect(offered.getByRole('link')).toHaveText([/Unlock PDF/]);
});

test('offers only multi-file tools for several images', async ({ page }) => {
  await page.goto('./');
  await page.locator('input[type=file]').setInputFiles([fixture('rgb.png'), fixture('gray.jpg')]);

  const offered = page.getByRole('heading', { name: 'What do you want to do?' }).locator('..');
  await expect(offered.getByRole('link')).toHaveText([
    /Compress Images/,
    /Convert Images/,
    /Images to PDF/,
  ]);
  await offered.getByRole('link', { name: /Images to PDF/ }).click();
  await expect(page.getByText('gray.jpg')).toBeVisible();
});

test('explains a file type it cannot open', async ({ page }) => {
  await page.goto('./');
  await page.locator('input[type=file]').setInputFiles({
    name: 'notes.txt',
    mimeType: 'text/plain',
    buffer: Buffer.from('hello'),
  });
  await expect(page.getByRole('alert')).toHaveText(
    'Only PDFs, images and Word documents can be opened here.',
  );
});

test('offers no tool for a file over the size limit, without reading it', async ({
  page,
}, testInfo) => {
  await page.addInitScript(() => Object.defineProperty(navigator, 'deviceMemory', { value: 4 }));
  await page.goto('./');
  const big = testInfo.outputPath('big.pdf');
  await writeFile(big, '');
  await truncate(big, 101 * 1024 * 1024); // sparse: no disk space used
  await page.locator('input[type=file]').setInputFiles(big);
  await expect(page.getByRole('alert')).toHaveText(
    'big.pdf is 101 MB. Files up to 100 MB work on this device.',
  );
  await expect(page.getByText('Checking the PDF…')).toHaveCount(0);
  await expect(page.getByText('What do you want to do?')).toHaveCount(0);
});

test('opens a popular tool from its shortcut', async ({ page }) => {
  await page.goto('./');
  await page
    .getByRole('list', { name: 'Popular tools' })
    .getByRole('link', { name: 'PDF to Word' })
    .click();
  await expect(page.getByRole('heading', { level: 1, name: 'PDF to Word' })).toBeVisible();
  await expect(page.getByRole('heading', { name: '1 Choose a PDF' })).toBeVisible();
});

test('shows one group of tools under its tab', async ({ page }) => {
  await page.goto('./');
  const panel = page.getByRole('tabpanel');
  await expect(page.getByRole('tab', { name: /All/ })).toHaveAttribute('aria-selected', 'true');
  await expect(panel.getByRole('link')).toHaveCount(16);
  await page.getByRole('tab', { name: /Security/ }).click();
  await expect(panel.getByRole('link')).toHaveCount(2);
  await expect(panel.getByRole('link', { name: /Unlock PDF/ })).toBeVisible();
  // Arrow keys move between tabs and choose.
  await page.keyboard.press('ArrowRight');
  await expect(page.getByRole('tab', { name: /Optimize & edit/ })).toBeFocused();
  await expect(panel.getByRole('link')).toHaveCount(4);
  await page.keyboard.press('Home');
  await expect(panel.getByRole('link')).toHaveCount(16);
});
