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
