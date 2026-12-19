import { describe, expect, it } from 'vitest';
import { formatBytes, isImage, stripExtension } from './files';

describe('formatBytes', () => {
  it.each([
    [0, '0 B'],
    [1023, '1023 B'],
    [1536, '1.5 KB'],
    [10 * 1024 * 1024, '10 MB'],
  ])('%d → %s', (input, expected) => {
    expect(formatBytes(input)).toBe(expected);
  });
});

describe('stripExtension', () => {
  it('removes only the last extension', () => {
    expect(stripExtension('a.b.pdf')).toBe('a.b');
  });
  it('keeps dotfiles and names without extension', () => {
    expect(stripExtension('.env')).toBe('.env');
    expect(stripExtension('notes')).toBe('notes');
  });
});

describe('isImage', () => {
  it('accepts image types and extensions', () => {
    expect(isImage(new File([], 'a.bin', { type: 'image/webp' }))).toBe(true);
    expect(isImage(new File([], 'Photo.JPG'))).toBe(true);
    expect(isImage(new File([], 'doc.pdf', { type: 'application/pdf' }))).toBe(false);
  });
});
