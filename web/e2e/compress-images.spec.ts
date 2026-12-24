import { readFile } from 'node:fs/promises';
import { expect, fixture, opened, test } from './fixtures';

/** Width and height from a JPEG's frame header. */
function jpegSize(jpeg: Buffer): [number, number] {
  let i = 2;
  while (i < jpeg.length) {
    const marker = jpeg[i + 1] as number;
    if (marker >= 0xc0 && marker <= 0xc2)
      return [jpeg.readUInt16BE(i + 7), jpeg.readUInt16BE(i + 5)];
    i += 2 + jpeg.readUInt16BE(i + 2);
  }
  return [0, 0];
}

test('makes a photo smaller, upright, scaled and without its hidden data', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await expect(page.getByRole('radio', { name: 'Recommended' })).toBeChecked();
  await page.locator('input[type=file]').setInputFiles(fixture('camera.jpg'));
  await page.getByRole('button', { name: 'Compress' }).click();

  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText(/% smaller/);
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const out = await readFile(await (await download).path());
  const original = await readFile(fixture('camera.jpg'));
  expect(out.length).toBeLessThan(original.length / 2);
  // Turned upright (orientation 6), then 2560 pixels on the longest side.
  expect(jpegSize(out)).toEqual([1600, 2560]);
  const text = out.toString('latin1');
  for (const hidden of ['Exif', 'Example Camera Co', 'Model 7']) expect(text).not.toContain(hidden);

  // The comparison moves with the arrow keys.
  const slider = page.getByRole('slider', { name: 'Compare original and compressed' });
  await slider.focus();
  await page.keyboard.press('ArrowLeft');
  await expect(slider).toHaveValue('49');
});

test('keeps an image that is already compact, without its hidden data', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.getByRole('radio', { name: 'Light' }).check();
  await page.locator('input[type=file]').setInputFiles(fixture('photo-exif6.jpg'));
  await page.getByRole('button', { name: 'Compress' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    'Already compact: kept as it was',
  );
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const out = await readFile(await (await download).path());
  // The image data is the original's, byte for byte.
  const original = await readFile(fixture('photo-exif6.jpg'));
  const scan = (b: Buffer) => b.subarray(b.indexOf(Buffer.from([0xff, 0xda])));
  expect(scan(out).equals(scan(original))).toBe(true);
  // Only the orientation stays of its Exif: still upright.
  expect(out.length).toBeLessThanOrEqual(original.length);
  const app1 = out.indexOf(Buffer.from([0xff, 0xe1]));
  expect(out.readUInt16BE(app1 + 2)).toBe(34);
});

test('gives several images as a ZIP, with a result for each', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page
    .locator('input[type=file]')
    .setInputFiles([fixture('camera.jpg'), fixture('rgba.png'), fixture('palette.png')]);
  await page.getByText('More options').click();
  await page.getByRole('radio', { name: 'WebP' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  await expect(result).toContainText('images.zip');
  await expect(result).toContainText(/3 images/);
  const list = page.getByRole('list', { name: 'Compressed images' });
  await expect(list.getByRole('button')).toHaveCount(3);
  await list.getByRole('button', { name: /rgba\.webp/ }).click();
  await expect(page.getByRole('img', { name: 'rgba.webp, compressed' })).toBeVisible();
});

test('cuts what a phone appends after the photo', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.getByRole('radio', { name: 'Light' }).check();
  const photo = await readFile(fixture('photo-exif6.jpg'));
  const video = Buffer.from('....ftypmp42 a motion photo with its own location');
  await page.locator('input[type=file]').setInputFiles({
    name: 'motion.jpg',
    mimeType: 'image/jpeg',
    buffer: Buffer.concat([photo, video]),
  });
  await page.getByRole('button', { name: 'Compress' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const out = await readFile(await (await download).path());
  expect(out.includes('ftyp')).toBe(false);
  expect(out.subarray(-2)).toEqual(Buffer.from([0xff, 0xd9]));
});

test('keeps an animation, without its hidden data', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('animated.webp'));
  await page.getByRole('button', { name: 'Compress' }).click();
  const result = page.getByRole('region', { name: 'Result' });
  const download = page.waitForEvent('download');
  await result.getByRole('button', { name: 'Download' }).click();
  const out = await readFile(await (await download).path());
  expect(out.includes('ANIM')).toBe(true);
  expect(out.includes('Example Camera Co')).toBe(false);
});

test('compresses the rest when one image cannot be opened', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  // A PNG header with damaged image data: its size reads, it doesn't decode.
  const png = await readFile(fixture('rgb.png'));
  const broken = Buffer.concat([png.subarray(0, 33), Buffer.alloc(40, 0x55)]);
  await page.locator('input[type=file]').setInputFiles([
    { name: 'camera.jpg', mimeType: 'image/jpeg', buffer: await readFile(fixture('camera.jpg')) },
    { name: 'broken.png', mimeType: 'image/png', buffer: broken },
  ]);
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(
    page.getByText(/broken\.png can't be opened.*The other images are done\./),
  ).toBeVisible();
  await expect(
    page.getByRole('list', { name: 'Compressed images' }).getByRole('button'),
  ).toHaveCount(1);
  // One image left: it comes as itself, not in a ZIP.
  await expect(page.getByRole('region', { name: 'Result' })).toContainText('camera.jpg');
});

test('keeps a 16-bit PNG lossless', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('gray16.png'));
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    'PNG kept lossless',
  );
  const download = page.waitForEvent('download');
  await page
    .getByRole('region', { name: 'Result' })
    .getByRole('button', { name: 'Download' })
    .click();
  const out = await readFile(await (await download).path());
  expect(out[24]).toBe(16); // IHDR bit depth
  expect(out.equals(await readFile(fixture('gray16.png')))).toBe(true);
});

test('names the reason for each image that fails', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  const png = await readFile(fixture('rgb.png'));
  const broken = (name: string) => ({
    name,
    mimeType: 'image/png',
    buffer: Buffer.concat([png.subarray(0, 33), Buffer.alloc(40, 0x55)]),
  });
  await page
    .locator('input[type=file]')
    .setInputFiles([
      broken('a.png'),
      broken('b.png'),
      { name: 'rgb.png', mimeType: 'image/png', buffer: png },
    ]);
  await page.getByRole('button', { name: 'Compress' }).click();
  const alert = page.getByRole('alert');
  await expect(alert).toContainText("2 images couldn't be compressed");
  await expect(alert).toContainText("a.png can't be opened");
  await expect(alert).toContainText("b.png can't be opened");
});

test('names every image when none can be compressed', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  const png = await readFile(fixture('rgb.png'));
  const buffer = Buffer.concat([png.subarray(0, 33), Buffer.alloc(40, 0x55)]);
  await page.locator('input[type=file]').setInputFiles([
    { name: 'a.png', mimeType: 'image/png', buffer },
    { name: 'b.png', mimeType: 'image/png', buffer },
  ]);
  await page.getByRole('button', { name: 'Compress' }).click();
  const alert = page.getByRole('alert');
  await expect(alert).toContainText('None of the images could be compressed.');
  await expect(alert).toContainText("a.png can't be opened");
  await expect(alert).toContainText("b.png can't be opened");
});
