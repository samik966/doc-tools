/// <reference lib="dom" />
import type { Page } from '@playwright/test';
import { expect, fixture, opened, test } from './fixtures';

/** The release caches holding a page, manifest and icons. */
const pageCaches = (page: Page) =>
  page.evaluate(async () =>
    (await caches.keys()).filter((name) => name.startsWith('doc-tools-page-')),
  );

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
  // The home picture loaded before the worker took the page: stored after.
  await expect.poll(() => cachedNames(page, 'paper-')).toHaveLength(1);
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
  await expect(page.getByRole('alert')).toContainText("isn't stored on this device yet");
  // Back online, trying again loads it: the failed download isn't kept.
  await context.setOffline(false);
  await page.getByRole('button', { name: 'Convert to PDF' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toBeVisible();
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
  const old = await pageCaches(page);
  expect(old).toEqual([expect.stringMatching(/-old$/)]);

  await page.evaluate(async () => (await navigator.serviceWorker.getRegistration())?.update());
  const notice = page.getByRole('status').filter({ hasText: 'A new version is ready.' });
  await expect(notice).toBeVisible();
  // The open page keeps its release until asked.
  expect(await pageCaches(page)).toContain(old[0]);

  await Promise.all([
    page.waitForEvent('load'),
    notice.getByRole('button', { name: 'Reload' }).click(),
  ]);
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  await expect(notice).toHaveCount(0);
  // The release before stays until the next update, for other tabs still on it.
  const now = await pageCaches(page);
  expect(now).toHaveLength(2);
  expect(now).toContain(old[0]);
  // Hashed files are shared, not copied: the engine used before is stored once.
  expect(await cachedNames(page, 'pdf_bg-')).toHaveLength(1);
});

test('stores the fonts for Latin text once Word to PDF is used', async ({ page, context }) => {
  await page.goto('./');
  await controlled(page);
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('report.docx'));
  await page.getByRole('button', { name: 'Convert to PDF' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toBeVisible();
  const base = async () =>
    (await cachedNames(page, '.woff')).filter(
      (name) => name.endsWith('.woff') && !/-ext-[\w-]{8}\.woff$/.test(name),
    );
  await expect.poll(async () => (await base()).length, { timeout: 15_000 }).toBe(20);

  await context.setOffline(true);
  await page.reload();
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('tables.docx'));
  await page.getByRole('button', { name: 'Convert to PDF' }).click();
  await expect(page.getByRole('region', { name: 'Result' })).toBeVisible();
});

test("doesn't install with another release's page", async ({ page, context }) => {
  // A CDN edge still serving the page from before the deploy.
  await context.route(/\/doc-tools\/$/, async (route) => {
    if (!route.request().serviceWorker()) return route.continue();
    const response = await route.fetch();
    await route.fulfill({ response, body: `${await response.text()}<!-- earlier -->` });
  });
  // Record the states the installing worker goes through.
  await page.addInitScript(() => {
    const states: string[] = [];
    Object.assign(window, { swStates: states });
    const sw = navigator.serviceWorker;
    const register = sw.register.bind(sw);
    sw.register = async (...args) => {
      const registration = await register(...args);
      const worker = registration.installing;
      worker?.addEventListener('statechange', () => states.push(worker.state));
      return registration;
    };
  });
  const states = () => page.evaluate(() => (window as unknown as { swStates: string[] }).swStates);
  await page.goto('./');
  await expect.poll(states).toContain('redundant');
  expect(await states()).toEqual(['redundant']);
  expect(await pageCaches(page)).toEqual([]);
});

test('updates every open tab', async ({ page, context }) => {
  await context.route('**/sw.js', async (route) => {
    const response = await route.fetch();
    const body = (await response.text()).replace(/"version":"(\w+)"/, '"version":"$1-old"');
    await route.fulfill({ response, body });
  });
  await page.goto('./');
  await controlled(page);
  const other = await context.newPage();
  await other.goto('./');
  await controlled(other);
  await context.unrouteAll();

  await page.evaluate(async () => (await navigator.serviceWorker.getRegistration())?.update());
  const notice = (p: Page) => p.getByRole('status').filter({ hasText: 'A new version is ready.' });
  await expect(notice(page)).toBeVisible();
  await expect(notice(other)).toBeVisible();
  await Promise.all([page.waitForEvent('load'), notice(page).getByRole('button').first().click()]);
  // The other tab's release is now active: its Reload only reloads.
  await Promise.all([
    other.waitForEvent('load'),
    notice(other).getByRole('button').first().click(),
  ]);
  await expect(notice(other)).toHaveCount(0);
});
