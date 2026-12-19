import { test as base, expect } from '@playwright/test';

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

export { expect };
