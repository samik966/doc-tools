import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

test('reorders, turns and removes pages from thumbnails', async ({ page }) => {
  await page.goto('./#/page-organizer');
  await opened(page, 'Organize Pages');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  const pages = page.getByRole('list', { name: 'Pages' }).getByRole('listitem');
  await expect(pages).toHaveCount(3);
  // Every thumbnail is drawn by the render engine.
  await expect(page.locator('[data-status="done"]')).toHaveCount(3);

  await page.getByRole('button', { name: 'Remove page 2' }).click();
  await page.getByRole('button', { name: 'Turn page 3 right' }).click();
  await page.getByRole('button', { name: 'Move page 3 earlier' }).click();
  await page.getByRole('button', { name: 'Move page 3 earlier' }).click();
  await expect(pages.first()).toHaveAccessibleName('Page 3');
  await expect(page.getByText('2 of 3 pages kept, 1 removed, 1 turned')).toBeVisible();
  await page.getByRole('button', { name: 'Save PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('inherited-3p-organized.pdf');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const text = (await readFile(await (await download).path())).toString('latin1');
  expect(text).toContain('/Count 2');
  // Pages are written in order. The fixture's pages inherit /Rotate 90:
  // page 3 turned once more, then page 1.
  expect([...text.matchAll(/\/Rotate (\d+)/g)].map((m) => m[1])).toEqual(['180', '90']);
});

test('explains password-protected files', async ({ page }) => {
  await page.goto('./#/page-organizer');
  await opened(page, 'Organize Pages');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('alert')).toContainText('password-protected');
});

test('returns focus to Save PDF after Cancel', async ({ page, context }) => {
  // Hold the PDF engine, which saves, so the job is still running when Cancel is pressed.
  await context.route('**/pdf_bg-*.wasm', () => {});
  await page.goto('./#/page-organizer');
  await opened(page, 'Organize Pages');
  await page.locator('input[type=file]').setInputFiles(fixture('inherited-3p.pdf'));
  await page.getByRole('button', { name: 'Remove page 2' }).click();
  const save = page.getByRole('button', { name: 'Save PDF' });
  await save.click();
  await page.getByRole('button', { name: 'Cancel' }).press('Enter');
  // Not "Undo all changes", which comes first in the bar.
  await expect(save).toBeFocused();
});

test('renders only the pages near view of a long PDF, keeping the focused one', async ({
  page,
}) => {
  await page.goto('./#/page-organizer');
  await opened(page, 'Organize Pages');
  await page.locator('input[type=file]').setInputFiles(fixture('long-300p.pdf'));
  const pages = page.getByRole('list', { name: 'Pages' }).getByRole('listitem');
  await expect(pages.first()).toHaveAccessibleName('Page 1');
  expect(await pages.count()).toBeLessThan(100);
  await expect(pages.first()).toHaveAttribute('aria-setsize', '300');

  const turn = page.getByRole('button', { name: 'Turn page 1 right' });
  await turn.focus();
  await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
  await expect(page.getByRole('listitem', { name: 'Page 300', exact: true })).toBeVisible();
  // Far from view, the focused card is still there, and still focused.
  await expect(turn).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByText('300 of 300 pages kept, 1 turned')).toBeVisible();
});
