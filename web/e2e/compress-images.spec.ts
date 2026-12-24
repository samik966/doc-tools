import { readFile } from 'node:fs/promises';
import type { Page } from '@playwright/test';
import { isWideGamut } from '../src/engines/image/gamut';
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

test('keeps a 16-bit PNG lossless at Light', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('gray16.png'));
  await page.getByRole('radio', { name: 'Light' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    'PNG kept lossless',
  );
  const out = await download(page);
  expect(out[24]).toBe(16); // IHDR bit depth
  expect(out.equals(await readFile(fixture('gray16.png')))).toBe(true);
});

/** The result's file. */
async function download(page: Page): Promise<Buffer> {
  const file = page.waitForEvent('download');
  await page
    .getByRole('region', { name: 'Result' })
    .getByRole('button', { name: 'Download' })
    .click();
  return readFile(await (await file).path());
}

/** A PNG's pixels as the browser decodes them (premultiplied, so a transparent pixel is 0, 0, 0, 0). */
function pixels(page: Page, png: Buffer): Promise<number[]> {
  return page.evaluate(async (bytes) => {
    const bitmap = await createImageBitmap(
      new Blob([new Uint8Array(bytes)], { type: 'image/png' }),
    );
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    const context = canvas.getContext('2d') as OffscreenCanvasRenderingContext2D;
    context.drawImage(bitmap, 0, 0);
    return Array.from(context.getImageData(0, 0, bitmap.width, bitmap.height).data);
  }, Array.from(png));
}

test('stores a PNG with few colours in a palette, every pixel kept', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('drawing.png'));
  await page.getByRole('radio', { name: 'Light' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    'every pixel kept in 6 colours',
  );
  const out = await download(page);
  const original = await readFile(fixture('drawing.png'));
  expect(out[25]).toBe(3); // IHDR colour type: palette
  expect(out.length).toBeLessThan(original.length);
  expect(out.includes('tEXt')).toBe(false);
  expect(await pixels(page, out)).toEqual(await pixels(page, original));
});

test('reduces a screenshot to 256 colours at Recommended', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('screenshot.png'));
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    /smaller, reduced to 2\d\d colours/,
  );
  const out = await download(page);
  const original = await readFile(fixture('screenshot.png'));
  expect(out[25]).toBe(3);
  expect(out.length).toBeLessThan(original.length * 0.7);
  // Close to the original on average: dithering moves pixels a little.
  const [a, b] = [await pixels(page, out), await pixels(page, original)];
  const mean = a.reduce((sum, v, i) => sum + Math.abs(v - (b[i] ?? 0)), 0) / a.length;
  expect(mean).toBeLessThan(3);
});

test('keeps a PNG lossless when fewer colours would show', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('gradient.png'));
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    /too many fine shades to reduce its colours unnoticed/i,
  );
});

test('reduces a scaled PNG from its drawn pixels', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  // A 2400 × 1500 drawing with soft edges: scaled to 1600 at Strong.
  const big = Buffer.from(
    await page.evaluate(async () => {
      const canvas = new OffscreenCanvas(2400, 1500);
      const c = canvas.getContext('2d') as OffscreenCanvasRenderingContext2D;
      c.fillStyle = '#eceeea';
      c.fillRect(0, 0, 2400, 1500);
      for (let i = 0; i < 40; i++) {
        c.fillStyle = `hsl(${i * 9} 60% 50%)`;
        c.beginPath();
        c.arc(60 * i, 750 + 400 * Math.sin(i), 120, 0, 7);
        c.fill();
      }
      const blob = await canvas.convertToBlob({ type: 'image/png' });
      return Array.from(new Uint8Array(await blob.arrayBuffer()));
    }),
  );
  await page
    .locator('input[type=file]')
    .setInputFiles({ name: 'big.png', mimeType: 'image/png', buffer: big });
  await page.getByRole('radio', { name: 'Strong' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    /reduced to \d+ colours/,
  );
  const out = await download(page);
  expect(out[25]).toBe(3);
  expect(out.readUInt32BE(16)).toBe(1600); // IHDR width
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

/**
 * A Display P3 image made in the page: its left half the P3 green no sRGB
 * colour reaches, the rest soft circles over noise or over grey.
 */
async function p3Image(
  page: Page,
  type: 'image/jpeg' | 'image/png',
  noise: boolean,
): Promise<Buffer> {
  const data = await page.evaluate(
    async ([type, noise]) => {
      const canvas = new OffscreenCanvas(2700, 600);
      const c = canvas.getContext('2d', {
        colorSpace: 'display-p3',
      }) as OffscreenCanvasRenderingContext2D;
      c.fillStyle = '#eceeea';
      c.fillRect(0, 0, 2700, 600);
      if (noise) {
        const tile = c.createImageData(300, 200);
        for (let i = 0; i < tile.data.length; i++) tile.data[i] = (i * 7919) % 251;
        for (let x = 1500; x < 2700; x += 300)
          for (let y = 0; y < 600; y += 200) c.putImageData(tile, x, y);
      }
      for (let i = 0; i < 20; i++) {
        c.fillStyle = `hsl(${i * 18} 60% 50%)`;
        c.beginPath();
        c.arc(1500 + 60 * i, 300 + 200 * Math.sin(i), 90, 0, 7);
        c.fill();
      }
      c.fillStyle = 'color(display-p3 0 1 0)';
      c.fillRect(0, 0, 1400, 600);
      const blob = await canvas.convertToBlob({ type, quality: 0.95 });
      return Array.from(new Uint8Array(await blob.arrayBuffer()));
    },
    [type, noise] as const,
  );
  return Buffer.from(data);
}

/** The top-left pixel as Display P3, from an image decoded in the page. */
function p3Corner(page: Page, image: Buffer): Promise<number[]> {
  return page.evaluate(async (bytes) => {
    const bitmap = await createImageBitmap(new Blob([new Uint8Array(bytes)]));
    const c = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d', {
      colorSpace: 'display-p3',
    }) as OffscreenCanvasRenderingContext2D;
    c.drawImage(bitmap, 0, 0);
    return Array.from(c.getImageData(10, 10, 1, 1, { colorSpace: 'display-p3' }).data);
  }, Array.from(image));
}

// Clipped to sRGB, P3 green reads about 117, 251, 75 in P3.
const P3_GREEN = (pixel: number[]) => (pixel[0] ?? 255) < 30 && (pixel[1] ?? 0) > 240;

test('keeps the wide colours of a Display P3 photo', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  const photo = await p3Image(page, 'image/jpeg', true);
  expect(P3_GREEN(await p3Corner(page, photo))).toBe(true);
  await page
    .locator('input[type=file]')
    .setInputFiles({ name: 'p3.jpg', mimeType: 'image/jpeg', buffer: photo });
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText('smaller');
  const out = await download(page);
  expect(out.length).toBeLessThan(photo.length);
  expect(await isWideGamut(out)).toBe(true);
  expect(P3_GREEN(await p3Corner(page, out))).toBe(true);
});

test('keeps the wide colours of a Display P3 PNG reduced to a palette', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  const shot = await p3Image(page, 'image/png', false);
  await page
    .locator('input[type=file]')
    .setInputFiles({ name: 'p3.png', mimeType: 'image/png', buffer: shot });
  await page.getByRole('radio', { name: 'Strong' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText(
    /reduced to \d+ colours/,
  );
  const out = await download(page);
  expect(out[25]).toBe(3); // palette
  expect(out.indexOf('iCCP')).toBeGreaterThan(0);
  expect(out.indexOf('iCCP')).toBeLessThan(out.indexOf('PLTE'));
  expect(await isWideGamut(out)).toBe(true);
  expect(P3_GREEN(await p3Corner(page, out))).toBe(true);
});

test('keeps an sRGB photo in sRGB', async ({ page }) => {
  await page.goto('./#/compress-images');
  await opened(page, 'Compress Images');
  await page.locator('input[type=file]').setInputFiles(fixture('camera.jpg'));
  await page.getByRole('radio', { name: 'Strong' }).check();
  await page.getByRole('button', { name: 'Compress' }).click();
  await expect(page.getByRole('list', { name: 'Compressed images' })).toContainText('smaller');
  expect(await isWideGamut(await download(page))).toBe(false);
});
