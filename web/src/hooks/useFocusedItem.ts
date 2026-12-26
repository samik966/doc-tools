import { type RefObject, useEffect, useState } from 'react';

/**
 * The item of a list holding keyboard focus, by the number in its
 * `data-item` attribute, or `null`. A list that renders only part of its
 * items (`useNearRows`) keeps this one, so scrolling away doesn't drop focus.
 */
export function useFocusedItem(list: RefObject<HTMLElement | null>): number | null {
  const [focused, setFocused] = useState<number | null>(null);
  useEffect(() => {
    // On the document: the list may appear after this runs (a file opening).
    const item = (target: EventTarget | null) => {
      const element = list.current;
      if (!element || !(target instanceof Element) || !element.contains(target)) return null;
      const value = target.closest('[data-item]')?.getAttribute('data-item');
      return value == null ? null : Number(value);
    };
    const into = (e: FocusEvent) => setFocused(item(e.target));
    document.addEventListener('focusin', into);
    return () => document.removeEventListener('focusin', into);
  }, [list]);
  return focused;
}
