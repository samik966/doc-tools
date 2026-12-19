import { execFileSync } from 'node:child_process';
import { expect, fixture, test } from './fixtures';

test('reorders, turns and removes pages from thumbnails', async ({ page }) => {
  await page.goto('./#/page-organizer');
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
  const path = await (await download).path();
  execFileSync('qpdf', ['--check', path]);
  // The fixture's pages inherit /Rotate 90: page 3 turned once more, then page 1.
  const qpdf = (...args: string[]) => execFileSync('qpdf', [...args, path], { encoding: 'utf8' });
  const { pages: written } = JSON.parse(qpdf('--json', '--json-key=pages'));
  const rotations = written.map(({ object }: { object: string }) => {
    const [id] = object.split(' ');
    return /\/Rotate (\d+)/.exec(qpdf(`--show-object=${id}`))?.[1];
  });
  expect(rotations).toEqual(['180', '90']);
});

test('explains password-protected files', async ({ page }) => {
  await page.goto('./#/page-organizer');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await expect(page.getByRole('alert')).toContainText('password-protected');
});
