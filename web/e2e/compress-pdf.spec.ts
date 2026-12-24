import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('compresses losslessly with object streams', async ({ page }) => {
  await page.goto('./');
  await page
    .getByRole('region', { name: 'All tools' })
    .getByRole('link', { name: /Compress PDF/ })
    .click();
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('uncompressed.pdf'));
  await page.getByRole('button', { name: 'Compress PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('uncompressed-compressed.pdf');
  await expect(result).toContainText(/\d+% smaller/);
  await expect(
    page.getByText('It has no pictures this tool can shrink; its structure'),
  ).toBeVisible();
  // Strong can't help a file without pictures.
  await expect(page.getByRole('button', { name: 'Try Strong' })).toHaveCount(0);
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
  // Recommended is chosen to begin with.
  await expect(page.getByRole('radio', { name: 'Recommended' })).toBeChecked();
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
  await expect(
    page.getByText(/^(All \d+ pictures were|\d+ of \d+ pictures) made smaller/),
  ).toBeVisible();

  // Strong shrinks the pictures further.
  await page.getByRole('button', { name: 'Try Strong' }).click();
  await expect(page.getByRole('radio', { name: 'Strong' })).toBeChecked();
  await expect(page.getByRole('button', { name: 'Try Strong' })).toHaveCount(0);
  const strong = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const smaller = await readFile(await (await strong).path());
  expect(smaller.byteLength).toBeLessThan(bytes.byteLength);
  expect(smaller.toString('latin1')).toMatch(/\/Width 288\b/);
});

test('keeps pictures exactly when asked', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('photos.pdf'));
  await page.getByText('More options').click();
  await page.getByRole('checkbox', { name: 'Keep pictures exactly' }).check();
  await page.getByRole('button', { name: 'Compress PDF' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toBeVisible();
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).not.toMatch(/\/Width 450\b/);
  await expect(page.getByRole('button', { name: 'Try Strong' })).toHaveCount(0);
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

test('takes a resolution and quality of its own under More options', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('photos.pdf'));
  await page.getByText('More options').click();
  await page.getByRole('radio', { name: '72 ppi: screen only' }).check();
  // No level has 72 ppi: none is shown as chosen.
  for (const level of ['Light', 'Recommended', 'Strong']) {
    await expect(page.getByRole('radio', { name: level, exact: true })).not.toBeChecked();
  }
  await expect(page.getByText('Pictures keep 72 pixels per inch')).toBeVisible();
  // Back to a level's values: that level again.
  await page.getByRole('radio', { name: '150 ppi: screen and home printing' }).check();
  await expect(page.getByRole('radio', { name: 'Recommended' })).toBeChecked();
  await page.getByRole('radio', { name: '72 ppi: screen only' }).check();

  await page.getByRole('button', { name: 'Compress PDF' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  // The photo shown 3 inches wide, at 72 pixels per inch.
  expect(text).toMatch(/\/Width 216\b/);
  // Strong asks for more than 72 ppi: it wouldn't be smaller.
  await expect(page.getByRole('button', { name: 'Try Strong' })).toHaveCount(0);
});

test('turns pictures black and white', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('photos.pdf'));
  await page.getByText('More options').click();
  await page.getByRole('checkbox', { name: 'Pictures in black and white' }).check();
  await page.getByRole('button', { name: 'Compress PDF' }).click();
  // Two colour pictures; the third is gray already.
  await expect(page.getByText('2 of 3 pictures turned black and white')).toBeVisible();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const pdf = await readFile(await (await download).path());
  // The picture shown 3 inches wide: its JPEG, decoded in the page.
  const text = pdf.toString('latin1');
  const at = text.search(/\/Width 450\b/);
  const start = text.indexOf('stream', at) + 'stream'.length;
  const body = pdf.subarray(text[start] === '\r' ? start + 2 : start + 1);
  const jpeg = body.subarray(0, body.indexOf(Buffer.from([0xff, 0xd9])) + 2);
  const spread = await page.evaluate(async (bytes) => {
    const bitmap = await createImageBitmap(
      new Blob([new Uint8Array(bytes)], { type: 'image/jpeg' }),
    );
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    const context = canvas.getContext('2d');
    if (!context) return -1;
    context.drawImage(bitmap, 0, 0);
    const px = context.getImageData(0, 0, bitmap.width, bitmap.height).data;
    let most = 0;
    for (let i = 0; i < px.length; i += 4) {
      const [r = 0, g = 0, b = 0] = px.subarray(i, i + 3);
      most = Math.max(most, Math.abs(r - g), Math.abs(g - b));
    }
    return most;
  }, Array.from(jpeg));
  // Gray within JPEG's rounding.
  expect(spread).toBeGreaterThanOrEqual(0);
  expect(spread).toBeLessThanOrEqual(3);
});

test('greys out the picture options while pictures are kept exactly', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.getByText('More options').click();
  await page.getByRole('checkbox', { name: 'Keep pictures exactly' }).check();
  await expect(page.getByRole('checkbox', { name: 'Pictures in black and white' })).toBeDisabled();
  await expect(page.getByRole('slider', { name: 'Picture quality' })).toBeDisabled();
  // Choosing a level shrinks pictures again.
  await page.getByRole('radio', { name: 'Strong' }).check();
  await expect(page.getByRole('checkbox', { name: 'Keep pictures exactly' })).not.toBeChecked();
});

test('leaves pictures without colour alone in black and white at Light', async ({ page }) => {
  await page.goto('./#/compress-pdf');
  await opened(page, 'Compress PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('gray-photos.pdf'));
  await page.getByRole('radio', { name: 'Light' }).check();
  await page.getByText('More options').click();
  await page.getByRole('checkbox', { name: 'Pictures in black and white' }).check();
  await page.getByRole('button', { name: 'Compress PDF' }).click();
  await expect(
    page.getByText('Its 2 pictures are already this size or smaller at this quality'),
  ).toBeVisible();
});
