import { describe, expect, it } from 'vitest';
import { cards, edit, move, output, toggleRemoved, turn, unchanged } from './pages';

describe('organizer pages', () => {
  it('starts unchanged', () => {
    expect(unchanged(cards(3))).toBe(true);
    expect(output(cards(2))).toEqual([
      { index: 0, turns: 0 },
      { index: 1, turns: 0 },
    ]);
  });

  it('moves, turns and removes pages', () => {
    let list = move(cards(3), 2, 0); // 2 0 1
    list = turn(list, 0, -1); // page 2 turned counterclockwise
    list = turn(list, 1, 5); // page 0: five quarter turns is one
    list = toggleRemoved(list, 2); // page 1 removed
    expect(unchanged(list)).toBe(false);
    expect(output(list)).toEqual([
      { index: 2, turns: 3 },
      { index: 0, turns: 1 },
    ]);
  });

  it('counts a full turn or a restored page as unchanged', () => {
    expect(unchanged(turn(turn(cards(1), 0, 1), 0, -1))).toBe(true);
    expect(unchanged(toggleRemoved(toggleRemoved(cards(2), 1), 1))).toBe(true);
  });
});

describe('edit', () => {
  it('applies each edit and ignores a move past either end', () => {
    let list = edit(cards(3), { type: 'move', from: 0, to: 2 });
    expect(list.map((c) => c.index)).toEqual([1, 2, 0]);
    expect(edit(list, { type: 'move', from: 0, to: -1 })).toBe(list);
    list = edit(list, { type: 'turn', at: 0, delta: 1 });
    list = edit(list, { type: 'toggle', at: 1 });
    expect(output(list)).toEqual([
      { index: 1, turns: 1 },
      { index: 0, turns: 0 },
    ]);
    expect(unchanged(edit(list, { type: 'reset', count: 3 }))).toBe(true);
  });
});
