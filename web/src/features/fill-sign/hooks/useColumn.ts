import { type RefObject, useLayoutEffect, useState } from 'react';

/** The pages' column: its width and the gap between pages, in pixels. */
export interface Column {
  width: number;
  gap: number;
}

/** Measure the pages' column, again whenever its width changes (window size, zoom). */
export function useColumn(column: RefObject<HTMLElement | null>, ready: boolean): Column {
  const [size, setSize] = useState<Column>({ width: 0, gap: 0 });
  useLayoutEffect(() => {
    const element = column.current;
    if (!ready || !element) return;
    const measure = () => {
      const width = element.clientWidth;
      const gap = Number.parseFloat(getComputedStyle(element).rowGap) || 0;
      setSize((was) => (was.width === width && was.gap === gap ? was : { width, gap }));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, [column, ready]);
  return size;
}
