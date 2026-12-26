import { type RefObject, useLayoutEffect, useState } from 'react';

/** Narrowest a card's column gets; more fit as the grid widens. */
const MIN_COLUMN = 160;

/** The grid's columns and their width, a card's height, and the gap, in pixels. */
export interface Grid {
  columns: number;
  /** A column's width. */
  column: number;
  /** A card's height. */
  row: number;
  gap: number;
}

/**
 * Measure the card grid: as many columns of at least 160 px as its width
 * fits, sharing it, with the gap from its CSS; a row from a card laid out at
 * its own height. Measured again when the grid's width or a card's height
 * changes (window size, fonts, zoom).
 */
export function useGrid(grid: RefObject<HTMLElement | null>, ready: boolean): Grid {
  const [size, setSize] = useState<Grid>({ columns: 1, column: MIN_COLUMN, row: 0, gap: 0 });
  useLayoutEffect(() => {
    const element = grid.current;
    if (!ready || !element) return;
    let card: Element | null = null;
    const measure = () => {
      const width = element.clientWidth;
      const gap = Number.parseFloat(getComputedStyle(element).rowGap) || 0;
      const columns = Math.max(1, Math.floor((width + gap) / (MIN_COLUMN + gap)));
      const column = (width - gap * (columns - 1)) / columns;
      const first = element.querySelector(':scope > li');
      if (first && first !== card) {
        if (card) observer.unobserve(card);
        card = first;
        observer.observe(card);
      }
      const row = first?.getBoundingClientRect().height ?? 0;
      setSize((was) =>
        was.columns === columns && was.column === column && was.row === row && was.gap === gap
          ? was
          : { columns, column, row, gap },
      );
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, [grid, ready]);
  return size;
}
