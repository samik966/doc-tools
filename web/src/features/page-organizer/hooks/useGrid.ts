import { type RefObject, useLayoutEffect, useState } from 'react';

/** The grid's columns, as the browser fits them, and its row stride in pixels. */
export interface Grid {
  columns: number;
  /** A card's height. */
  row: number;
  gap: number;
}

/**
 * Measure the card grid: its columns come from its CSS (`auto-fill`), a row
 * from a card laid out at its own height. Measured again when the grid's
 * width or a card's height changes (window size, fonts, zoom).
 */
export function useGrid(grid: RefObject<HTMLElement | null>, ready: boolean): Grid {
  const [size, setSize] = useState<Grid>({ columns: 1, row: 0, gap: 0 });
  useLayoutEffect(() => {
    const element = grid.current;
    if (!ready || !element) return;
    let card: Element | null = null;
    const measure = () => {
      const style = getComputedStyle(element);
      const columns = Math.max(1, style.gridTemplateColumns.split(' ').filter(Boolean).length);
      const gap = Number.parseFloat(style.rowGap) || 0;
      const first = element.querySelector(':scope > li');
      if (first && first !== card) {
        if (card) observer.unobserve(card);
        card = first;
        observer.observe(card);
      }
      const row = first?.getBoundingClientRect().height ?? 0;
      setSize((was) =>
        was.columns === columns && was.row === row && was.gap === gap ? was : { columns, row, gap },
      );
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, [grid, ready]);
  return size;
}
