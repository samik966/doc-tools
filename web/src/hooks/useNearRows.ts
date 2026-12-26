import { type RefObject, useLayoutEffect, useRef, useState } from 'react';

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

/** Where the list stands in the viewport: its top, and the viewport's height. */
interface View {
  top: number;
  height: number;
}

const near = ({ top, height }: View, ends: readonly number[], margin: number) =>
  rowsBetween(ends, -top - margin, -top + height + margin);

/**
 * Which rows of a long list are within `margin` pixels of the window's
 * viewport, so that only those are rendered: a page of thousands then lays
 * out and paints as one of a few dozen. `ends` gives each row's bottom from
 * the list's top, as `rowsBetween` takes it. Follows the window's scrolling
 * and resizing, a frame at a time, rendering again only when the rows
 * change. Worked out from `ends` as given, so it never lags a new layout.
 */
export function useNearRows(
  list: RefObject<HTMLElement | null>,
  ends: readonly number[],
  margin: number,
): NearRows {
  const [view, setView] = useState<View | null>(null);
  const latest = useRef({ ends, margin, view });
  latest.current = { ends, margin, view };
  useLayoutEffect(() => {
    let frame = 0;
    const update = () => {
      frame = 0;
      const element = list.current;
      if (!element) return;
      const next = { top: element.getBoundingClientRect().top, height: innerHeight };
      const { ends, margin, view } = latest.current;
      if (view) {
        const [was, now] = [near(view, ends, margin), near(next, ends, margin)];
        if (was.first === now.first && was.last === now.last) return;
      }
      setView(next);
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
  }, [list]);
  // A new layout may move the list's top (a document opening above it).
  // biome-ignore lint/correctness/useExhaustiveDependencies: measured again when the rows change.
  useLayoutEffect(() => {
    const element = list.current;
    if (!element) return;
    const top = element.getBoundingClientRect().top;
    setView((was) =>
      was && was.top === top && was.height === innerHeight ? was : { top, height: innerHeight },
    );
  }, [list, ends]);
  return view ? near(view, ends, margin) : { first: 0, last: -1 };
}
