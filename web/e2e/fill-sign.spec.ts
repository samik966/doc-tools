import { readFile } from 'node:fs/promises';
import type { Page } from '@playwright/test';
import { expect, fixture, opened, test } from './fixtures';

async function open(page: Page) {
  await page.goto('./#/fill-sign');
  await opened(page, 'Fill & Sign PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('form.pdf'));
}

/** Draws a stroke across the signature pad. */
async function draw(page: Page) {
  const pad = page.getByLabel('Signature pad: draw your signature');
  const b = await pad.boundingBox();
  if (!b) throw new Error('No signature pad');
  await page.mouse.move(b.x + b.width * 0.2, b.y + b.height * 0.6);
  await page.mouse.down();
  for (let i = 1; i <= 20; i++)
    await page.mouse.move(
      b.x + b.width * (0.2 + 0.03 * i),
      b.y + b.height * (0.6 - 0.2 * Math.sin(i / 3)),
    );
  await page.mouse.up();
}

async function save(page: Page): Promise<string> {
  await page.getByRole('button', { name: 'Save PDF' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('form-signed.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  return (await readFile(await (await download).path())).toString('latin1');
}

test('fills the form and signs one signature on two places', async ({ page }) => {
  await open(page);
  await page.getByRole('textbox', { name: 'name', exact: true }).fill('Ada Lovelace');
  await page.getByRole('checkbox', { name: 'newsletter' }).check();
  await page.getByRole('combobox', { name: 'plan' }).selectOption('Yearly');

  await page.getByRole('button', { name: 'Signature', exact: true }).click();
  await draw(page);
  await page.getByRole('button', { name: 'Use signature' }).click();
  // The new mark takes the focus once the dialog has closed.
  await expect(page.getByRole('button', { name: 'Signature on the page' })).toBeFocused();
  // Its tools are beside it, not inside the button, so assistive technology lists them.
  await expect(
    page.getByRole('button', { name: 'Signature on the page' }).getByRole('button'),
  ).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Remove', exact: true })).toBeVisible();
  // The bar fits its column: in a small window every button is in view.
  await page.setViewportSize({ width: 960, height: 800 });
  await expect(page.getByRole('button', { name: 'New signature' })).toBeInViewport({ ratio: 1 });
  // The same signature again: placed at once, embedded once.
  await page.getByRole('button', { name: 'Signature', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Signature on the page' })).toHaveCount(2);
  await page.getByRole('button', { name: 'Tick', exact: true }).click();
  await expect(page.getByText('3 marks on 1 page.')).toBeVisible();

  const pdf = await save(page);
  expect(pdf).toMatch(/\/V ?\(Ada Lovelace\)/);
  expect(pdf).toMatch(/\/V ?\/Yes/);
  expect(pdf).toMatch(/\/V ?\(Yearly\)/);
  // One picture and its transparency mask.
  expect(pdf.match(/\/Subtype ?\/Image/g)).toHaveLength(2);
  expect(pdf.match(/\/SMask/g)).toHaveLength(1);
});

test('places text and a date, edits and removes marks by keyboard, and locks the form', async ({
  page,
}) => {
  await open(page);
  await page.getByRole('button', { name: 'Text', exact: true }).click();
  await page.keyboard.type('Member no. 2041');
  await page.keyboard.press('Escape');
  // Nudged by the arrow keys, 10 points a press with Shift.
  await page.keyboard.press('Shift+ArrowDown');
  await page.getByRole('button', { name: 'Cross', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Cross on the page' })).toBeFocused();
  await page.keyboard.press('Delete');
  await expect(page.getByRole('button', { name: 'Cross on the page' })).toHaveCount(0);
  await page.getByRole('button', { name: 'Date', exact: true }).click();
  await page.getByLabel('Text size').selectOption('18');
  await page.getByRole('button', { name: 'Blue ink' }).click();
  await page.getByRole('checkbox', { name: /Lock the answers/ }).check();

  const pdf = await save(page);
  expect(pdf).toContain('(Member no. 2041) Tj');
  expect(pdf).toMatch(/0\.1 0\.2 0\.6 rg/);
  expect(pdf).toMatch(/\/F\d+ 18 Tf/);
  // Locked: the form is gone.
  expect(pdf).not.toContain('/AcroForm');
  // Picking the page only deselects: the result stays.
  await page.locator('[data-page="0"]').click({ position: { x: 5, y: 5 } });
  await expect(page.getByRole('region', { name: 'Result' })).toBeVisible();
});

test('uses a picture as the signature, and explains one that cannot be read', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Signature', exact: true }).click();
  await page.getByRole('radio', { name: 'Use a picture' }).check();
  await page.getByLabel(/A photo or scan/).setInputFiles(fixture('broken-xref.pdf'));
  await expect(page.getByRole('alert')).toContainText("can't be read");
  await page.getByLabel(/A photo or scan/).setInputFiles(fixture('drawing.png'));
  await expect(page.getByRole('button', { name: 'Signature on the page' })).toHaveCount(1);
  // A format the engine doesn't embed (WebP) is drawn again as a PNG, so it saves too.
  await page.getByRole('button', { name: 'New signature' }).click();
  await page.getByLabel(/A photo or scan/).setInputFiles(fixture('animated.webp'));
  await expect(page.getByRole('button', { name: 'Signature on the page' })).toHaveCount(2);
  const pdf = await save(page);
  expect(pdf).toContain('/SMask');
  expect(pdf.match(/\/Subtype ?\/Image/g)?.length).toBeGreaterThanOrEqual(3);
});

test('renders only the pages near view of a long PDF, keeping those with marks', async ({
  page,
}) => {
  await page.goto('./#/fill-sign');
  await opened(page, 'Fill & Sign PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('long-300p.pdf'));
  const sheets = page.locator('[data-page]');
  await expect(sheets.first()).toHaveAccessibleName('Page 1');
  expect(await sheets.count()).toBeLessThan(20);

  await page.getByRole('button', { name: 'Tick', exact: true }).click();
  await expect(page.getByText('1 mark on 1 page')).toBeVisible();
  await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
  await expect(page.getByRole('region', { name: 'Page 300', exact: true })).toBeVisible();
  // The marked page stays, far from view; the pages between are gone.
  await expect(page.getByRole('region', { name: 'Page 1', exact: true })).toBeAttached();
  await expect(page.getByRole('region', { name: 'Page 150', exact: true })).not.toBeAttached();
  expect(await sheets.count()).toBeLessThan(20);
});

test('fills answers in scripts that need shaping, and locks them', async ({ page }) => {
  await open(page);
  await page.getByRole('textbox', { name: 'name', exact: true }).fill('नमस्ते दुनिया');
  await page.getByRole('checkbox', { name: /Lock the answers/ }).check();
  const pdf = await save(page);
  // Drawn into the page in the bundled Devanagari font, the form removed.
  expect(pdf).toMatch(/NotoSansDevanagari/);
  expect(pdf).not.toMatch(/\/AcroForm/);
  expect(pdf).toMatch(/\/ActualText/);
});
