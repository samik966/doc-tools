import { readFile } from 'node:fs/promises';
import { inflateRawSync } from 'node:zlib';
import { expect, fixture, opened, test } from './fixtures';

test('converts a PDF to a Word document', async ({ page }) => {
  await page.goto('./#/pdf-to-word');
  await opened(page, 'PDF to Word');
  await page.locator('input[type=file]').setInputFiles(fixture('article.pdf'));
  await page.getByRole('button', { name: 'Convert to Word' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('article.docx');
  await expect(result).toContainText('2 pages');
  await expect(result).not.toContainText('left out');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const docx = await readFile(await (await download).path());
  const parts = unzip(docx);
  expect([...parts.keys()]).toEqual([
    '[Content_Types].xml',
    '_rels/.rels',
    'word/document.xml',
    'word/styles.xml',
    'word/numbering.xml',
    'word/settings.xml',
    'word/_rels/document.xml.rels',
  ]);
  const document = parts.get('word/document.xml') ?? '';
  expect(document).toContain('<w:pStyle w:val="Heading1"/>');
  expect(document).toContain('Converting a Document');
  expect(document).toContain('<w:pageBreakBefore/>');
});

test('converts drawn tables to Word tables', async ({ page }) => {
  await page.goto('./#/pdf-to-word');
  await opened(page, 'PDF to Word');
  await page.locator('input[type=file]').setInputFiles(fixture('tables.pdf'));
  await page.getByRole('button', { name: 'Convert to Word' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('tables.docx');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const document =
    unzip(await readFile(await (await download).path())).get('word/document.xml') ?? '';
  expect(document.split('<w:tbl>')).toHaveLength(4);
  expect(document).toContain('<w:tblHeader/>');
  expect(document).toContain('<w:gridSpan w:val="2"/>');
});

test('carries links, headers and footers', async ({ page }) => {
  await page.goto('./#/pdf-to-word');
  await opened(page, 'PDF to Word');
  await page.locator('input[type=file]').setInputFiles(fixture('headers.pdf'));
  await page.getByRole('button', { name: 'Convert to Word' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('headers.docx');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const parts = unzip(await readFile(await (await download).path()));
  expect(parts.get('word/footer1.xml')).toContain('w:instr=" NUMPAGES "');
  expect(parts.get('word/_rels/document.xml.rels')).toContain('Target="https://example.com/"');
});

test('carries pictures', async ({ page }) => {
  await page.goto('./#/pdf-to-word');
  await opened(page, 'PDF to Word');
  await page.locator('input[type=file]').setInputFiles(fixture('pictures.pdf'));
  await page.getByRole('button', { name: 'Convert to Word' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('pictures.docx');
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const parts = unzip(await readFile(await (await download).path()));
  expect([...parts.keys()].filter((n) => n.startsWith('word/media/'))).toHaveLength(4);
  expect(parts.get('word/document.xml')?.split('<w:drawing>')).toHaveLength(6);
});

test('explains a PDF that needs a password', async ({ page }) => {
  await page.goto('./#/pdf-to-word');
  await opened(page, 'PDF to Word');
  await page.locator('input[type=file]').setInputFiles(fixture('encrypted-user.pdf'));
  await page.getByRole('button', { name: 'Convert to Word' }).click();
  await expect(page.getByRole('alert')).toContainText('password-protected');
});

/** A ZIP's entries, read through the local headers: name to inflated text. */
function unzip(zip: Buffer): Map<string, string> {
  const parts = new Map<string, string>();
  let pos = 0;
  while (zip.readUInt32LE(pos) === 0x04034b50) {
    const method = zip.readUInt16LE(pos + 8);
    const packed = zip.readUInt32LE(pos + 18);
    const nameLength = zip.readUInt16LE(pos + 26);
    const start = pos + 30 + nameLength + zip.readUInt16LE(pos + 28);
    const name = zip.toString('utf8', pos + 30, pos + 30 + nameLength);
    const data = zip.subarray(start, start + packed);
    parts.set(name, (method === 8 ? inflateRawSync(data) : data).toString('utf8'));
    pos = start + packed;
  }
  return parts;
}
