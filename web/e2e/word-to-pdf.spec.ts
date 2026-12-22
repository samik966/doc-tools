import { readFile } from 'node:fs/promises';
import { constants, inflateSync } from 'node:zlib';
import { expect, fixture, opened, test } from './fixtures';

test('converts a Word document to a PDF with real text', async ({ page }) => {
  await page.goto('./');
  await page.locator('input[type=file]').setInputFiles(fixture('report.docx'));
  const offered = page.getByRole('heading', { name: 'What do you want to do?' }).locator('..');
  await expect(offered.getByRole('link')).toHaveText([/Word to PDF/]);
  await offered.getByRole('link', { name: /Word to PDF/ }).click();
  await opened(page, 'Word to PDF');
  await expect(page.getByText('report.docx')).toBeVisible();
  await page.getByRole('button', { name: 'Convert to PDF' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('report.pdf');
  await expect(result).toContainText('4 pages');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const pdf = (await readFile(await (await download).path())).toString('latin1');
  // The PDF engine packed the objects into compressed object streams.
  expect(pdf).toContain('/Type/ObjStm');
  const objects = inflated(pdf);
  // Fonts are embedded as TrueType subsets with a ToUnicode map, so the text can be copied.
  expect(objects).toContain('/FontFile2');
  expect(objects).toContain('/ToUnicode');
  expect(objects).toContain('/Count 4');
});

test('draws pictures, decoding a PNG with transparency in the browser', async ({ page }) => {
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('pictures.docx'));
  await page.getByRole('button', { name: 'Convert to PDF' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('1 page');
  // Every picture is drawn: none reported as left out.
  await expect(result).not.toContainText('left out');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const pdf = (await readFile(await (await download).path())).toString('latin1');
  // Five image files, each written once; the transparent one with a soft mask.
  expect(pdf.match(/\/Subtype\s*\/Image/g)?.length ?? 0).toBeGreaterThanOrEqual(5);
  expect(pdf + inflated(pdf)).toContain('/SMask');
});

test('places footnotes and endnotes', async ({ page }) => {
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles(fixture('notes.docx'));
  await page.getByRole('button', { name: 'Convert to PDF' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  // A long footnote continues onto the second page, the endnotes follow the text there.
  await expect(result).toContainText('2 pages');
  await expect(result).not.toContainText('left out');
});

/** The object streams' contents, inflated. */
function inflated(pdf: string): string {
  const parts: string[] = [];
  for (const match of pdf.matchAll(/\/Type\/ObjStm[^>]*>>\s*stream\r?\n/g)) {
    const start = match.index + match[0].length;
    const data = Buffer.from(pdf.slice(start, pdf.indexOf('endstream', start)), 'latin1');
    parts.push(inflateSync(data, { finishFlush: constants.Z_SYNC_FLUSH }).toString('latin1'));
  }
  return parts.join('\n');
}

test('explains a file that is not a .docx', async ({ page }) => {
  await page.goto('./#/word-to-pdf');
  await opened(page, 'Word to PDF');
  await page.locator('input[type=file]').setInputFiles({
    name: 'old.doc',
    mimeType: 'application/msword',
    buffer: Buffer.from([0xd0, 0xcf, 0x11, 0xe0]),
  });
  await expect(page.getByRole('status')).toContainText("isn't a Word document");
});
