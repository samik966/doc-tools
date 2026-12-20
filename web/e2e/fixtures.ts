import { test as base, expect, type Page } from '@playwright/test';

export const fixture = (name: string) =>
  new URL(`../../tests/fixtures/${name}`, import.meta.url).pathname;

/**
 * Every test fails if the page requests anything from another origin:
 * the app must never send files (or anything else) off the device.
 */
export const test = base.extend({
  page: async ({ page, baseURL }, use) => {
    const origin = new URL(baseURL ?? '').origin;
    const external: string[] = [];
    page.on('request', (req) => {
      const url = new URL(req.url());
      if (!['data:', 'blob:'].includes(url.protocol) && url.origin !== origin)
        external.push(req.url());
    });
    await use(page);
    expect(external, 'requests to other origins').toEqual([]);
  },
});

/**
 * Wait until a tool's page has replaced the previous one. Route changes run
 * as view transitions, so the old page stays in the DOM for a frame.
 */
export async function opened(page: Page, title: string): Promise<void> {
  await expect(page.getByRole('heading', { level: 1, name: title, exact: true })).toBeVisible();
}

export { expect };
