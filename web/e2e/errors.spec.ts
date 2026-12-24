import { writeFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('offers to unlock a password-protected PDF, with the file loaded', async ({ page }) => {
  await page.goto('./#/rotate-pdf');
  await opened(page, 'Rotate PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('alert')).toContainText('password-protected');
  await page.getByRole('link', { name: 'Unlock it first' }).click();
  await opened(page, 'Unlock PDF');
  await expect(page.getByText('encrypted-user.pdf')).toBeVisible();
});

test('offers to unlock from the page organizer too', async ({ page }) => {
  await page.goto('./#/page-organizer');
  await opened(page, 'Organize Pages');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await page.getByRole('link', { name: 'Unlock it first' }).click();
  await opened(page, 'Unlock PDF');
  await expect(page.getByText('encrypted-user.pdf')).toBeVisible();
});

test('offers to try again when an engine fails to download', async ({ page, context }) => {
  await context.route('**/*.wasm', (route) => route.abort('internetdisconnected'));
  await page.goto('./#/rotate-pdf');
  await opened(page, 'Rotate PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('text-2p.pdf'));
  await expect(page.getByRole('alert')).toContainText("couldn't be downloaded");

  await context.unroute('**/*.wasm');
  await page.getByRole('button', { name: 'Try again' }).click();
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Rotate PDF' })).toBeEnabled();
});

test('says up front when the browser lacks what the tools need', async ({ page }) => {
  await page.addInitScript(() => {
    // biome-ignore lint/suspicious/noExplicitAny: removing a global for the test
    delete (globalThis as any).OffscreenCanvas;
  });
  await page.goto('./');
  await expect(page.getByRole('alert')).toContainText(
    'This browser is missing features some tools need (OffscreenCanvas)',
  );
});

test('flags a protected PDF in Merge before merging', async ({ page }) => {
  await page.goto('./#/merge-pdf');
  await opened(page, 'Merge PDF');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('text-2p.pdf'), fixture('encrypted-user.pdf'), fixture('text-2p.pdf')]);
  const list = page.getByRole('list', { name: 'Selected files' });
  await expect(list.getByRole('alert')).toHaveText(
    'Password-protected. Unlock it first, then add it again.',
  );
  const merge = page.getByRole('button', { name: 'Merge PDFs' });
  await expect(merge).toBeDisabled();
  await page.getByRole('button', { name: 'Remove encrypted-user.pdf' }).click();
  await expect(merge).toBeEnabled();
});

test('flags a picture with too many pixels from its header alone', async ({ page }, testInfo) => {
  await page.goto('./#/image-convert');
  await opened(page, 'Convert Images');
  // A PNG header claiming 20000 × 10000 pixels, with no image data after it.
  const header = Buffer.from([
    0x89, 0x50, 0x4e, 0x47, 13, 10, 26, 10, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 0x4e, 0x20,
    0, 0, 0x27, 0x10, 8, 6, 0, 0, 0,
  ]);
  const huge = testInfo.outputPath('huge.png');
  await writeFile(huge, header);
  await page.locator('input[type=file]').setInputFiles([huge, fixture('rgb.png')]);
  await expect(page.getByRole('list', { name: 'Selected files' }).getByRole('alert')).toHaveText(
    'This picture is 20000 × 10000 pixels (200 megapixels). Pictures up to 150 megapixels work on this device.',
  );
  await expect(page.getByRole('button', { name: /^Convert/ })).toBeDisabled();
});

test('names an old or locked Word file as soon as it is chosen', async ({ page }) => {
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  const ole = Buffer.from([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0, 0, 0, 0]);
  await page.locator('input[type=file]').setInputFiles({
    name: 'locked.docx',
    mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    buffer: ole,
  });
  await expect(page.getByRole('alert')).toContainText('Save it as .docx without a password');
  await expect(page.getByRole('button', { name: 'Convert to PDF' })).toBeDisabled();
});

test('checks a PDF for PDF to Word as soon as it is chosen', async ({ page }) => {
  await page.goto('./#/pdf-to-word');
  await opened(page, 'PDF to Word');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('link', { name: 'Unlock it first' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Convert to Word' })).toBeDisabled();
});

test('cancels a running job and runs it again', async ({ page, context }) => {
  // Hold the engine's download, so the job is still running when Cancel is pressed.
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await context.route('**/docx_bg-*.wasm', async (route) => {
    await held;
    await route.continue();
  });
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('report.docx'));
  const convert = page.getByRole('button', { name: 'Convert to PDF' });
  await convert.click();
  await expect(page.getByRole('status')).toContainText('Converting…');
  await page.getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByRole('status')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(convert).toBeEnabled();
  await expect(convert).toBeFocused();

  release();
  await convert.click();
  await expect(page.getByRole('region', { name: 'Result' })).toContainText('report.pdf');
});
