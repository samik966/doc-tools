/** How much smaller the result is, e.g. "32% smaller". */
export function describeSaving(before: number, after: number, smaller: boolean): string {
  if (!smaller || before <= 0) return 'already compact: this is the original file';
  const percent = Math.floor(((before - after) / before) * 100);
  return percent < 1 ? 'less than 1% smaller' : `${percent}% smaller`;
}
