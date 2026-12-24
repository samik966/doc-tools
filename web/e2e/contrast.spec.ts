import type { Locator } from '@playwright/test';
import { expect, fixture, opened, test } from './fixtures';

/** WCAG contrast of an element's text against the first opaque background behind it. */
async function contrast(locator: Locator): Promise<number> {
  return locator.evaluate((element) => {
    const rgb = (value: string) => (value.match(/[\d.]+/g) ?? []).map(Number);
    const luminance = ([r, g, b]: number[]) =>
      [r, g, b]
        .map((c) => (c ?? 0) / 255)
        .map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4))
        .reduce((sum, c, i) => sum + c * ([0.2126, 0.7152, 0.0722][i] ?? 0), 0);
    let back: number[] = [];
    for (let at: Element | null = element; at; at = at.parentElement) {
      const value = rgb(getComputedStyle(at).backgroundColor);
      if (value.length === 3 || value[3] === 1) {
        back = value;
        break;
      }
    }
    const style = getComputedStyle(element);
    // Opacity of the element and its parents mixes the text into the background.
    let alpha = 1;
    for (let at: Element | null = element; at; at = at.parentElement) {
      alpha *= Number(getComputedStyle(at).opacity);
    }
    const fore = rgb(style.color)
      .slice(0, 3)
      .map((c, i) => c * alpha + (back[i] ?? 0) * (1 - alpha));
    const [a, b] = [luminance(fore), luminance(back)].sort((x, y) => y - x);
    return ((a ?? 0) + 0.05) / ((b ?? 0) + 0.05);
  });
}

for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(`${colorScheme} theme on a phone`, () => {
    test.use({
      colorScheme,
      viewport: { width: 390, height: 844 },
      isMobile: true,
      hasTouch: true,
    });

    test('keeps the size limit and a disabled button readable', async ({ page }) => {
      // A phone's memory, so its limit shows whatever machine runs the test.
      await page.addInitScript(() =>
        Object.defineProperty(navigator, 'deviceMemory', { value: 4 }),
      );
      await page.goto('./#/unlock-pdf');
      await opened(page, 'Unlock PDF');
      expect(await contrast(page.getByText('Up to 100 MB'))).toBeGreaterThanOrEqual(4.5);
      const unlock = page.getByRole('button', { name: 'Unlock' });
      await expect(unlock).toBeDisabled();
      expect(await contrast(unlock)).toBeGreaterThanOrEqual(4.5);
    });

    test('keeps disabled options readable', async ({ page }) => {
      await page.goto('./#/compress-pdf');
      await opened(page, 'Compress PDF');
      await page.locator('input[type=file]').setInputFiles(fixture('gray-photos.pdf'));
      await page.getByText('More options').click();
      await page.getByRole('checkbox', { name: /Keep pictures exactly/ }).check();
      const option = page.getByText('96 ppi', { exact: true });
      expect(await contrast(option)).toBeGreaterThanOrEqual(4.5);
    });
  });
}
