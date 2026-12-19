import type { OrganizedPage } from '@/engines/pdf/client';

/** A page as shown in the organizer. */
export interface Card {
  /** 0-based index in the source; also the card's stable key. */
  index: number;
  /** Clockwise quarter turns, 0–3. */
  turns: number;
  removed: boolean;
}

export const cards = (count: number): Card[] =>
  Array.from({ length: count }, (_, index) => ({ index, turns: 0, removed: false }));

export function move(list: Card[], from: number, to: number): Card[] {
  const next = [...list];
  const [card] = next.splice(from, 1);
  if (card) next.splice(to, 0, card);
  return next;
}

/** Turn a card by `delta` quarter turns (negative for counterclockwise). */
export const turn = (list: Card[], at: number, delta: number): Card[] =>
  list.map((c, i) => (i === at ? { ...c, turns: (((c.turns + delta) % 4) + 4) % 4 } : c));

export const toggleRemoved = (list: Card[], at: number): Card[] =>
  list.map((c, i) => (i === at ? { ...c, removed: !c.removed } : c));

/** The pages to write, in order. */
export const output = (list: Card[]): OrganizedPage[] =>
  list.filter((c) => !c.removed).map(({ index, turns }) => ({ index, turns }));

/** Whether the cards still describe the source document as it is. */
export const unchanged = (list: Card[]): boolean =>
  list.every((c, i) => c.index === i && c.turns === 0 && !c.removed);

export type Edit =
  | { type: 'move'; from: number; to: number }
  | { type: 'turn'; at: number; delta: number }
  | { type: 'toggle'; at: number }
  | { type: 'reset'; count: number };

/** Reducer over the cards, for `useReducer`: its dispatch is stable, so cards can be memoised. */
export function edit(list: Card[], action: Edit): Card[] {
  switch (action.type) {
    case 'move':
      return action.to < 0 || action.to >= list.length ? list : move(list, action.from, action.to);
    case 'turn':
      return turn(list, action.at, action.delta);
    case 'toggle':
      return toggleRemoved(list, action.at);
    case 'reset':
      return cards(action.count);
  }
}
