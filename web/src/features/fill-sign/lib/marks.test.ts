import { describe, expect, it } from 'vitest';
import {
  clampBox,
  covered,
  freeSpot,
  marksReducer,
  type NewMark,
  NO_MARKS,
  today,
  toSpecs,
} from './marks';

const A4: [number, number] = [595, 842];
const tick: NewMark = { kind: 'check', page: 0, x: 100, y: 100, w: 14, h: 14, ink: 'black' };
const text: NewMark = {
  kind: 'text',
  page: 0,
  x: 100,
  y: 200,
  w: 0,
  h: 0,
  ink: 'blue',
  text: 'Ada',
  size: 12,
};

describe('marks', () => {
  it('adds, edits, selects and removes marks', () => {
    let state = marksReducer(NO_MARKS, { type: 'add', mark: tick });
    state = marksReducer(state, { type: 'add', mark: text });
    expect(state.marks.map((m) => m.id)).toEqual([1, 2]);
    expect(state.selected).toBe(2);
    state = marksReducer(state, { type: 'text', id: 2, text: 'Ada Lovelace' });
    state = marksReducer(state, { type: 'size', id: 2, size: 18 });
    state = marksReducer(state, { type: 'place', id: 1, x: 5, y: 6 });
    expect(state.marks[1]).toMatchObject({ text: 'Ada Lovelace', size: 18 });
    expect(state.marks[0]).toMatchObject({ x: 5, y: 6, w: 14, h: 14 });
    state = marksReducer(state, { type: 'remove', id: 2 });
    expect(state.selected).toBeNull();
    state = marksReducer(state, { type: 'clear' });
    expect(state.marks).toEqual([]);
    // Ids are never reused, so a stale reference can't reach a new mark.
    expect(marksReducer(state, { type: 'add', mark: tick }).marks[0]?.id).toBe(3);
  });

  it('writes the date in figures where the month name may lack a font', () => {
    const day = new Date(2026, 11, 26);
    expect(today('en-US', day)).toBe('December 26, 2026');
    expect(today('ru', day)).toMatch(/декабря/);
    expect(today('ka', day)).toMatch(/^[\d./ -]+$/);
    expect(today('ar-EG', day)).toMatch(/^[\d./ -]+$/);
  });

  it('finds a signature put in a field', () => {
    const sig = {
      id: 1,
      kind: 'picture',
      picture: 1,
      page: 0,
      x: 110,
      y: 102,
      w: 80,
      h: 16,
      ink: 'black',
    } as const;
    expect(covered([100, 100, 100, 20], 0, [sig])).toBe(true);
    expect(covered([100, 100, 100, 20], 1, [sig])).toBe(false);
    expect(covered([300, 100, 100, 20], 0, [sig])).toBe(false);
  });

  it('keeps boxes on the page', () => {
    expect(clampBox(-5, 900, 14, 14, A4)).toEqual({ x: 0, y: 828 });
    expect(clampBox(590, 10, 14, 14, A4)).toEqual({ x: 581, y: 10 });
  });

  it('moves new marks off marks they would cover', () => {
    const placed = marksReducer(NO_MARKS, { type: 'add', mark: tick }).marks;
    expect(freeSpot(tick, placed, A4).y).toBe(124);
    // Empty text is given room to grow before it is measured.
    expect(freeSpot({ ...text, x: 90, y: 95, text: '' }, placed, A4).y).toBe(119);
    expect(freeSpot({ ...tick, page: 1 }, placed, A4).y).toBe(100);
    // Near the bottom, new text stays on the page, by its estimated height.
    const low: NewMark = { ...text, y: 830, text: '' };
    expect(freeSpot(low, [], A4).y).toBeCloseTo(842 - 12 * 1.15);
  });

  it('builds engine marks, sending each picture once and skipping empty text', () => {
    const signature = new Uint8Array([1, 2, 3]).buffer;
    let state = NO_MARKS;
    for (const mark of [
      { ...text, text: '  ' },
      { ...text, text: 'Ada' },
      { kind: 'picture', page: 0, x: 1, y: 2, w: 30, h: 10, ink: 'black', picture: 7 },
      { kind: 'picture', page: 1, x: 1, y: 2, w: 30, h: 10, ink: 'black', picture: 7 },
      { kind: 'picture', page: 1, x: 1, y: 2, w: 30, h: 10, ink: 'black', picture: 8 },
    ] as NewMark[])
      state = marksReducer(state, { type: 'add', mark });
    const specs = toSpecs(state.marks, new Map([[7, signature]]));
    expect(specs.map((s) => s.kind)).toEqual(['text', 'picture', 'picture']);
    expect(specs[0]).toMatchObject({ rect: [100, 200, 0, 0], color: [0.1, 0.2, 0.6], size: 12 });
    const [a, b] = specs.slice(1).map((s) => (s.kind === 'picture' ? s.image : undefined));
    // A copy, as the engine call takes its buffers; shared by both marks.
    expect(a).toBe(b);
    expect(a).not.toBe(signature);
  });
});
