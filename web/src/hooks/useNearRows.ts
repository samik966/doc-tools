import { type RefObject, useLayoutEffect, useState } from 'react';

/** Rows `first` to `last` (inclusive) are near the viewport; `last` < `first` when none. */
export interface NearRows {
  first: number;
  last: number;
}

/**
 * The rows that overlap `[from, to)`, where `ends[i]` is the bottom of row i
 * (with the gap after it), measured from the list's top. Binary search: a
 * long list costs nothing per scroll.
 */
export function rowsBetween(ends: readonly number[], from: number, to: number): NearRows {
  const after = (y: number) => {
    let low = 0;
    let high = ends.length;
    while (low < high) {
      const mid = (low + high) >> 1;
      if ((ends[mid] ?? 0) <= y) low = mid + 1;
      else high = mid;
    }
    return low;
  };
  const first = after(from);
  const last = Math.min(ends.length - 1, after(to - 1));
  return { first, last };
}

/**
 * Which rows of a long list are within `margin` pixels of the window's
 * viewport, so that only those are rendered: a page of thousands then lays
 * out and paints as one of a few dozen. `ends` gives each row's bottom from
 * the list's top, as `rowsBetween` takes it. Follows the window's scrolling
 * and resizing, a frame at a time.
 */
export function useNearRows(
  list: RefObject<HTMLElement | null>,
  ends: readonly number[],
  margin: number,
): NearRows {
  const [near, setNear] = useState<NearRows>({ first: 0, last: -1 });
  useLayoutEffect(() => {
    const element = list.current;
    if (!element) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const top = element.getBoundingClientRect().top;
      const next = rowsBetween(ends, -top - margin, -top + innerHeight + margin);
      setNear((was) => (was.first === next.first && was.last === next.last ? was : next));
    };
    const soon = () => {
      frame ||= requestAnimationFrame(update);
    };
    update();
    addEventListener('scroll', soon, { passive: true });
    addEventListener('resize', soon);
    return () => {
      cancelAnimationFrame(frame);
      removeEventListener('scroll', soon);
      removeEventListener('resize', soon);
    };
  }, [list, ends, margin]);
  return near;
}
