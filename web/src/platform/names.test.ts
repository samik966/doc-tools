import { describe, expect, it } from 'vitest';
import { outputNames } from './names';

describe('outputNames', () => {
  it('takes an extension per input', () => {
    expect(outputNames(['a.png', 'a.jpg', 'b.gif'], ['png', 'jpg', 'jpg'])).toEqual([
      'a.png',
      'a.jpg',
      'b.jpg',
    ]);
  });

  it('replaces the extension', () => {
    expect(outputNames(['a.png', 'b.final.jpeg', 'c'], 'webp')).toEqual([
      'a.webp',
      'b.final.webp',
      'c.webp',
    ]);
  });

  it('numbers names that would collide, ignoring case', () => {
    expect(outputNames(['photo.png', 'Photo.jpg', 'photo.gif', 'photo-2.bmp'], 'jpg')).toEqual([
      'photo.jpg',
      'Photo-2.jpg',
      'photo-3.jpg',
      'photo-2-2.jpg',
    ]);
  });
});
