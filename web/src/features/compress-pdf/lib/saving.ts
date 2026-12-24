import type { CompressResult } from '@/engines/pdf/client';

/** How much smaller the result is, e.g. "32% smaller". */
export function describeSaving(before: number, after: number, smaller: boolean): string {
  if (!smaller || before <= 0) return 'already compact: this is the original file';
  const percent = Math.floor(((before - after) / before) * 100);
  return percent < 1 ? 'less than 1% smaller' : `${percent}% smaller`;
}

const pictures = (n: number) => `${n} ${n === 1 ? 'picture' : 'pictures'}`;

/** What happened to the pictures, or why the file didn't get smaller. */
export function describePictures({ smaller, pictures: p }: CompressResult): string | undefined {
  if (!p) {
    return smaller
      ? undefined
      : 'Its structure is already packed tightly, and pictures were kept as they are.';
  }
  if (!p.complete) {
    return `Its pages are too complex to measure the size its pictures are shown at, so they were kept as they are${smaller ? '; its structure was packed more tightly' : ''}.`;
  }
  if (p.found === 0 && p.unreadable > 0) {
    return `This browser couldn't read its ${pictures(p.unreadable)}, so they were kept as they are${smaller ? '; its structure was packed more tightly' : ''}.`;
  }
  if (p.found === 0) {
    return smaller
      ? 'It has no pictures this tool can shrink; its structure was packed more tightly.'
      : "It has no pictures this tool can shrink (photos and screenshots in colour or gray), and its structure is already packed tightly. Text and drawings can't be made smaller without losing them.";
  }
  if (p.replaced === 0) {
    return `Its ${pictures(p.found)} are already this size or smaller at this quality, so they were kept as they are.`;
  }
  if (!smaller) {
    return `${p.replaced} of ${pictures(p.found)} changed, but the file as a whole didn't get smaller, so this is the original.`;
  }
  if (p.grayed > 0) {
    const others = p.replaced - p.grayed;
    const grayed =
      p.grayed === p.found
        ? `${p.found === 1 ? 'Its picture' : `All ${pictures(p.found)}`} turned black and white`
        : `${p.grayed} of ${pictures(p.found)} turned black and white`;
    return `${grayed}${others > 0 ? `; ${others} more made smaller` : ''}.`;
  }
  return p.replaced === p.found
    ? `${p.found === 1 ? 'Its picture was' : `All ${pictures(p.found)} were`} made smaller.`
    : `${p.replaced} of ${pictures(p.found)} made smaller; the others were already compact.`;
}
