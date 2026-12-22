/// <reference lib="dom" />
import type { Page } from '@playwright/test';
import { expect, fixture, opened, test } from './fixtures';

/** Wait until the service worker has installed and controls the page. */
async function controlled(page: Page): Promise<void> {
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null);
}

/** The cached paths whose name contains `part`. */
const cachedNames = (page: Page, part: string) =>
  page.evaluate(async (part) => {
    const names: string[] = [];
    for (const key of await caches.keys())
      for (const req of await (await caches.open(key)).keys())
        if (req.url.includes(part)) names.push(new URL(req.url).pathname);
    return names;
  }, part);

async function merge(page: Page): Promise<void> {
  await page.goto('./#/merge-pdf');
  await opened(page, 'Merge PDF');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('text-2p.pdf'), fixture('inherited-3p.pdf')]);
  await page.getByRole('button', { name: 'Merge PDFs' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toContainText('merged.pdf');
}

test('works offline after a visit, with the tools used', async ({ page, context }) => {
  await page.goto('./');
  await controlled(page);
  await merge(page);
  // The engine is stored as it streams to the page.
  await expect.poll(() => cachedNames(page, 'pdf_bg-')).toHaveLength(1);

  await context.setOffline(true);
  await page.reload();
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  await merge(page);

  // A tool never used needs its engine from the network the first time.
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('report.docx'));
  await page.getByRole('button', { name: 'Convert to PDF' }).click();
  await expect(page.getByRole('alert')).toContainText('needs a connection the first time');
});

test('is installable', async ({ page }) => {
  await page.goto('./');
  const href = await page.locator('link[rel=manifest]').getAttribute('href');
  const manifest = await (await page.request.get(href ?? '')).json();
  expect(manifest.display).toBe('standalone');
  for (const icon of manifest.icons) {
    const response = await page.request.get(new URL(icon.src, page.url()).href);
    expect(response.headers()['content-type']).toBe('image/png');
  }
});

test('offers a new version and switches to it on reload', async ({ page, context }) => {
  // Install an older release: the same service worker with other bytes.
  // (The browser's update checks bypass routing; its first fetch doesn't.)
  await context.route('**/sw.js', async (route) => {
    const response = await route.fetch();
    const body = (await response.text()).replace(/"version":"(\w+)"/, '"version":"$1-old"');
    await route.fulfill({ response, body });
  });
  await page.goto('./');
  await controlled(page);
  await context.unrouteAll();
  await merge(page);
  await expect.poll(() => cachedNames(page, 'pdf_bg-')).toHaveLength(1);
  const old = await page.evaluate(() => caches.keys());
  expect(old[0]).toMatch(/-old$/);

  await page.evaluate(async () => (await navigator.serviceWorker.getRegistration())?.update());
  const notice = page.getByRole('status').filter({ hasText: 'A new version is ready.' });
  await expect(notice).toBeVisible();
  // The open page keeps its release until asked.
  expect(await page.evaluate(() => caches.keys())).toContain(old[0]);

  await Promise.all([
    page.waitForEvent('load'),
    notice.getByRole('button', { name: 'Reload' }).click(),
  ]);
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  await expect(notice).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => caches.keys())).toHaveLength(1);
  expect(await page.evaluate(() => caches.keys())).not.toContain(old[0]);
  // The engine used before moved to the new release's cache.
  expect(await cachedNames(page, 'pdf_bg-')).toHaveLength(1);
});
