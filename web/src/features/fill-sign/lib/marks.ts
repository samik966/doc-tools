import type { MarkSpec } from '@/engines/pdf/client';

/** Ink colours a mark can take, as RGB from 0 to 1. */
export const INKS = {
  black: [0, 0, 0],
  blue: [0.1, 0.2, 0.6],
} as const satisfies Record<string, [number, number, number]>;
export type Ink = keyof typeof INKS;

/** Text sizes offered, in points. */
export const TEXT_SIZES = [10, 12, 14, 18, 24] as const;

/**
 * A mark on a page: `x`, `y` (top-left corner), `w` and `h` in points on the page as displayed.
 * A text mark's box follows its text; the others are sized by the user.
 */
export type Mark = {
  id: number;
  page: number;
  x: number;
  y: number;
  w: number;
  h: number;
  ink: Ink;
} & (
  | { kind: 'text'; text: string; size: number }
  | { kind: 'check' | 'cross' }
  /** `picture`: a key of the tool's pictures (a signature drawn or chosen). */
  | { kind: 'picture'; picture: number }
);

export type NewMark = Mark extends infer M ? (M extends Mark ? Omit<M, 'id'> : never) : never;

export type MarkAction =
  | { type: 'add'; mark: NewMark }
  | { type: 'place'; id: number; x: number; y: number; w?: number; h?: number }
  | { type: 'text'; id: number; text: string }
  | { type: 'size'; id: number; size: number }
  | { type: 'ink'; id: number; ink: Ink }
  | { type: 'remove'; id: number }
  | { type: 'select'; id: number | null }
  | { type: 'clear' };

export interface MarksState {
  marks: Mark[];
  /** The mark last added or picked: its tools show, and keys move it. */
  selected: number | null;
  next: number;
}

export const NO_MARKS: MarksState = { marks: [], selected: null, next: 1 };

export function marksReducer(state: MarksState, action: MarkAction): MarksState {
  const change = (id: number, patch: (m: Mark) => Mark) => ({
    ...state,
    marks: state.marks.map((m) => (m.id === id ? patch(m) : m)),
  });
  switch (action.type) {
    case 'add': {
      const mark = { ...action.mark, id: state.next } as Mark;
      return { marks: [...state.marks, mark], selected: mark.id, next: state.next + 1 };
    }
    case 'place':
      return change(action.id, (m) => ({
        ...m,
        x: action.x,
        y: action.y,
        w: action.w ?? m.w,
        h: action.h ?? m.h,
      }));
    case 'text':
      return change(action.id, (m) => (m.kind === 'text' ? { ...m, text: action.text } : m));
    case 'size':
      return change(action.id, (m) => (m.kind === 'text' ? { ...m, size: action.size } : m));
    case 'ink':
      return change(action.id, (m) => ({ ...m, ink: action.ink }));
    case 'remove':
      return {
        ...state,
        marks: state.marks.filter((m) => m.id !== action.id),
        selected: state.selected === action.id ? null : state.selected,
      };
    case 'select':
      return { ...state, selected: action.id };
    case 'clear':
      return { ...NO_MARKS, next: state.next };
  }
}

/** Keeps a box of `w` × `h` points inside a page of `width` × `height`. */
export function clampBox(
  x: number,
  y: number,
  w: number,
  h: number,
  [width, height]: [number, number],
): { x: number; y: number } {
  return {
    x: Math.min(Math.max(x, 0), Math.max(width - w, 0)),
    y: Math.min(Math.max(y, 0), Math.max(height - h, 0)),
  };
}

/** How far a new mark moves down from one already at its place, in points. */
const STEP = 24;

/**
 * A mark's box in points. Text is measured by the page as it lays it out; until then, an
 * estimate from its size and length.
 */
function boxOf(m: NewMark): [number, number, number, number] {
  if (m.kind !== 'text' || m.w > 0) return [m.x, m.y, m.w, m.h];
  const lines = m.text.split('\n');
  const longest = Math.max(12, ...lines.map((l) => l.length));
  return [m.x, m.y, longest * m.size * 0.55, lines.length * m.size * 1.15];
}

const overlap = (a: number[], b: number[]) =>
  (a[0] ?? 0) < (b[0] ?? 0) + (b[2] ?? 0) &&
  (b[0] ?? 0) < (a[0] ?? 0) + (a[2] ?? 0) &&
  (a[1] ?? 0) < (b[1] ?? 0) + (b[3] ?? 0) &&
  (b[1] ?? 0) < (a[1] ?? 0) + (a[3] ?? 0);

/**
 * `mark` moved down, a step at a time, off the marks it would cover on its page, so marks
 * added one after another stay in sight; kept on a page of `size`.
 */
export function freeSpot<M extends NewMark>(mark: M, marks: Mark[], size: [number, number]): M {
  const box = boxOf(mark);
  const others = marks.filter((m) => m.page === mark.page).map(boxOf);
  for (let i = 0; i < 20 && others.some((o) => overlap(box, o)); i++) box[1] += STEP;
  return { ...mark, ...clampBox(mark.x, box[1], box[2], box[3], size) };
}

/** Today as people write it where the browser is set, e.g. "26 December 2026". */
export function today(locale?: string, date = new Date()): string {
  const long = new Intl.DateTimeFormat(locale, { dateStyle: 'long' }).format(date);
  // Month names in scripts the bundled fonts may lack (Georgian, Armenian, Ethiopic…) would fail
  // the save: those get the date in figures, in the locale's order.
  if (/^[\p{Script=Latin}\p{Script=Greek}\p{Script=Cyrillic}\p{Script=Common}]*$/u.test(long))
    return long;
  return new Intl.DateTimeFormat(locale, { dateStyle: 'short', numberingSystem: 'latn' })
    .format(date)
    .replace(/[\u200e\u200f\u061c]/g, '');
}

/** Whether a picture mark on `page` has its centre inside `box`: a signature put in a field. */
export function covered(
  box: [number, number, number, number],
  page: number,
  marks: Mark[],
): boolean {
  const [x, y, w, h] = box;
  return marks.some((m) => {
    if (m.kind !== 'picture' || m.page !== page) return false;
    const cx = m.x + m.w / 2;
    const cy = m.y + m.h / 2;
    return cx >= x && cx <= x + w && cy >= y && cy <= y + h;
  });
}

/** Whether a mark has something to place: text that isn't blank, or any other mark. */
export function placeable(mark: Mark): boolean {
  return mark.kind !== 'text' || mark.text.trim() !== '';
}

/**
 * The marks as the PDF engine takes them, skipping text left empty. Each picture is copied once,
 * as the engine call takes the buffers it is given.
 */
export function toSpecs(marks: Mark[], pictures: ReadonlyMap<number, ArrayBuffer>): MarkSpec[] {
  const copies = new Map<number, ArrayBuffer>();
  return marks.flatMap((m): MarkSpec[] => {
    const base = {
      page: m.page,
      rect: [m.x, m.y, m.w, m.h] as [number, number, number, number],
      color: [...INKS[m.ink]] as [number, number, number],
    };
    switch (m.kind) {
      case 'text':
        return placeable(m) ? [{ ...base, kind: 'text', text: m.text, size: m.size }] : [];
      case 'picture': {
        const source = pictures.get(m.picture);
        if (!source) return [];
        let image = copies.get(m.picture);
        if (!image) {
          image = source.slice(0);
          copies.set(m.picture, image);
        }
        return [{ ...base, kind: 'picture', image }];
      }
      default:
        return [{ ...base, kind: m.kind }];
    }
  });
}
