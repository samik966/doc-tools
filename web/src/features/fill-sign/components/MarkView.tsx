import {
  type KeyboardEvent,
  type PointerEvent,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { Icon } from '@/components/Icon';
import { clampBox, INKS, type Ink, type Mark, type MarkAction, TEXT_SIZES } from '../lib/marks';
import styles from './MarkView.module.css';

interface Props {
  mark: Mark;
  /** The page's displayed size in points. */
  page: [number, number];
  selected: boolean;
  /** Object URL of a picture mark's picture. */
  picture?: string | undefined;
  dispatch: (action: MarkAction) => void;
  onSelect: (id: number) => void;
}

/** Pointer travel, in pixels, before a press becomes a drag. */
const DRAG_PX = 3;
/** Smallest side a picture can be resized to, in points. */
const MIN_SIDE = 8;

const css = (ink: Ink) => `rgb(${INKS[ink].map((c) => Math.round(c * 255)).join(' ')})`;
const pt = (n: number) => `calc(var(--pt) * ${n})`;

const NAMES = { text: 'Text', check: 'Tick', cross: 'Cross', picture: 'Signature' } as const;

/**
 * A mark on the page: dragged to move it, arrow keys to nudge it (Shift for 10 points), Delete to
 * remove it. Text is edited in place: double-click or Enter. A selected mark shows its tools.
 */
export function MarkView({ mark, page, selected, picture, dispatch, onSelect }: Props) {
  /** The positioned mark, holding the box, its handle and its tools side by side. */
  const outer = useRef<HTMLDivElement>(null);
  /** The box that is dragged, focused and named. */
  const box = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLSpanElement>(null);
  /** Leaving the text with Escape gives the focus back to the box. */
  const refocus = useRef(false);
  const [editing, setEditing] = useState(mark.kind === 'text' && mark.text === '');

  // A new mark mounts selected: take the focus, so keys act on it at once (text edits instead).
  // biome-ignore lint/correctness/useExhaustiveDependencies: only as the mark is added.
  useEffect(() => {
    if (!selected || editing) return;
    // After this frame's work: a mark added from the signature dialog mounts while the dialog,
    // which makes the rest of the page inert, is still open, and closing it moves the focus back.
    const frame = requestAnimationFrame(() => box.current?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(frame);
  }, []);

  // Text made larger or longer stays on the page: fit it back in once laid out.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs as the text's size or content changes.
  useLayoutEffect(() => {
    if (mark.kind !== 'text') return;
    const { w, h } = measure();
    const fit = clampBox(mark.x, mark.y, w, h, page);
    // Keep the measured box too, so new marks are moved off it.
    const moved = fit.x !== mark.x || fit.y !== mark.y;
    if (moved || Math.abs(w - mark.w) > 0.5 || Math.abs(h - mark.h) > 0.5)
      dispatch({ type: 'place', id: mark.id, ...fit, w, h });
  }, [mark.kind === 'text' && mark.size, mark.kind === 'text' && mark.text]);

  // Start editing new text with the caret in it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: fills the span once, as editing starts.
  useEffect(() => {
    if (!editing && refocus.current) {
      refocus.current = false;
      box.current?.focus();
    }
    if (!editing || !text.current) return;
    // The editing span is its own element (keyed), filled here, so React never writes into it.
    text.current.textContent = mark.kind === 'text' ? mark.text : '';
    text.current.focus();
    const range = document.createRange();
    range.selectNodeContents(text.current);
    range.collapse(false);
    getSelection()?.removeAllRanges();
    getSelection()?.addRange(range);
  }, [editing]);

  /** Points per CSS pixel, and the mark's size in points as laid out. */
  const measure = () => {
    const element = outer.current;
    const sheet = element?.offsetParent as HTMLElement | null;
    const scale = sheet ? page[0] / sheet.clientWidth : 1;
    return {
      scale,
      w: mark.kind === 'text' ? (element?.offsetWidth ?? 0) * scale : mark.w,
      h: mark.kind === 'text' ? (element?.offsetHeight ?? 0) * scale : mark.h,
    };
  };
  const moveTo = (x: number, y: number) => {
    const { w, h } = measure();
    dispatch({ type: 'place', id: mark.id, ...clampBox(x, y, w, h, page), w, h });
  };

  const drag = (e: PointerEvent, resize: boolean) => {
    if (editing || e.button !== 0) return;
    e.stopPropagation();
    onSelect(mark.id);
    const element = e.currentTarget as HTMLElement;
    element.setPointerCapture(e.pointerId);
    const { scale } = measure();
    const start = { cx: e.clientX, cy: e.clientY, ...mark };
    let moved = false;
    const move = (m: globalThis.PointerEvent) => {
      // Only the pointer that began the drag moves the mark.
      if (m.pointerId !== e.pointerId) return;
      const dx = (m.clientX - start.cx) * scale;
      const dy = (m.clientY - start.cy) * scale;
      if (!moved && Math.hypot(m.clientX - start.cx, m.clientY - start.cy) < DRAG_PX) return;
      moved = true;
      if (!resize) return moveTo(start.x + dx, start.y + dy);
      // Pictures keep their shape; ticks and crosses stay square.
      const aspect = start.w / start.h;
      // Both sides at least MIN_SIDE; then within the page, from the mark's corner.
      const smallest = Math.max(MIN_SIDE, MIN_SIDE * aspect);
      const largest = Math.min(page[0] - start.x, (page[1] - start.y) * aspect);
      const w = Math.max(
        Math.min(Math.max(start.w + dx, smallest), largest),
        Math.min(smallest, largest),
      );
      dispatch({ type: 'place', id: mark.id, x: start.x, y: start.y, w, h: w / aspect });
    };
    const end = (u: globalThis.PointerEvent) => {
      if (u.pointerId !== e.pointerId) return;
      element.removeEventListener('pointermove', move);
      element.removeEventListener('pointerup', end);
      element.removeEventListener('pointercancel', end);
    };
    element.addEventListener('pointermove', move);
    element.addEventListener('pointerup', end);
    element.addEventListener('pointercancel', end);
  };

  const keys = (e: KeyboardEvent) => {
    const step = e.shiftKey ? 10 : 1;
    const by: Record<string, [number, number]> = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, -step],
      ArrowDown: [0, step],
    };
    const delta = by[e.key];
    if (delta) {
      e.preventDefault();
      moveTo(mark.x + delta[0], mark.y + delta[1]);
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault();
      dispatch({ type: 'remove', id: mark.id });
    } else if (e.key === 'Enter' && mark.kind === 'text') {
      e.preventDefault();
      setEditing(true);
    }
  };

  const label =
    mark.kind === 'text' ? `Text: ${mark.text || 'empty'}` : `${NAMES[mark.kind]} on the page`;
  const leave = (e: KeyboardEvent) => {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    refocus.current = true;
    setEditing(false);
  };

  // The box, its text editor, handle and tools are siblings: a button holds no other controls.
  return (
    <div
      ref={outer}
      className={styles.mark}
      data-kind={mark.kind}
      data-selected={selected || undefined}
      data-editing={editing || undefined}
      style={{
        left: pt(mark.x),
        top: pt(mark.y),
        ...(mark.kind === 'text'
          ? { fontSize: pt(mark.size) }
          : { width: pt(mark.w), height: pt(mark.h) }),
        color: css(mark.ink),
      }}
    >
      {editing && mark.kind === 'text' ? (
        // biome-ignore lint/a11y/useSemanticElements: laid out as the engine lays text out, which a <textarea> can't be.
        <span
          ref={text}
          className={styles.text}
          contentEditable="plaintext-only"
          role="textbox"
          aria-multiline="true"
          aria-label="Text"
          tabIndex={0}
          onInput={(e) =>
            dispatch({ type: 'text', id: mark.id, text: e.currentTarget.textContent ?? '' })
          }
          onKeyDown={leave}
          onBlur={() => setEditing(false)}
        />
      ) : (
        // biome-ignore lint/a11y/useSemanticElements: a box dragged with a pointer, so not a <button>.
        <div
          ref={box}
          role="button"
          tabIndex={0}
          aria-label={label}
          aria-pressed={selected}
          className={styles.face}
          onPointerDown={(e) => drag(e, false)}
          onDoubleClick={() => mark.kind === 'text' && setEditing(true)}
          onFocus={() => onSelect(mark.id)}
          onKeyDown={keys}
        >
          {mark.kind === 'text' && <span className={styles.text}>{mark.text || '\u00a0'}</span>}
          {mark.kind === 'check' && (
            <svg viewBox="0 0 10 10" className={styles.stroke} aria-hidden="true">
              <path d="M1.1 5.4L3.9 8.6 8.9 1.4" />
            </svg>
          )}
          {mark.kind === 'cross' && (
            <svg viewBox="0 0 10 10" className={styles.stroke} aria-hidden="true">
              <path d="M1.4 1.4l7.2 7.2M8.6 1.4L1.4 8.6" />
            </svg>
          )}
          {mark.kind === 'picture' && picture && (
            <img src={picture} alt="" className={styles.picture} draggable={false} />
          )}
        </div>
      )}
      {selected && !editing && mark.kind !== 'text' && (
        <span className={styles.resize} aria-hidden="true" onPointerDown={(e) => drag(e, true)} />
      )}
      {selected && !editing && (
        <MarkTools mark={mark} dispatch={dispatch} onEdit={() => setEditing(true)} />
      )}
    </div>
  );
}

/** Tools for the selected mark, above it: text size, ink, edit, remove. */
function MarkTools({
  mark,
  dispatch,
  onEdit,
}: {
  mark: Mark;
  dispatch: (action: MarkAction) => void;
  onEdit: () => void;
}) {
  const tools = useRef<HTMLDivElement>(null);
  // Keep the tools inside the page: shift them back from either edge.
  // biome-ignore lint/correctness/useExhaustiveDependencies: measured again as the mark moves or resizes, not on every render.
  useLayoutEffect(() => {
    const element = tools.current;
    const sheet = element?.closest('[data-page]');
    if (!element || !sheet) return;
    element.style.translate = '';
    delete element.dataset.below;
    const s = sheet.getBoundingClientRect();
    // Below the mark when above it they'd leave the page or sit under the bar of tools.
    const bar = sheet.closest('[data-viewer]')?.querySelector('[role="toolbar"]');
    const top = Math.max(s.top, bar?.getBoundingClientRect().bottom ?? s.top);
    if (element.getBoundingClientRect().top < top) element.dataset.below = '';
    const r = element.getBoundingClientRect();
    const shift = Math.max(Math.min(s.right - r.right, 0), s.left - r.left);
    if (shift) element.style.translate = `${shift}px 0`;
  }, [mark.x, mark.y, mark.w, mark.h, mark.kind === 'text' && mark.size]);
  return (
    // Presses on the tools stay with them: they neither drag the mark nor deselect it.
    <div ref={tools} className={styles.tools} onPointerDown={(e) => e.stopPropagation()}>
      {mark.kind === 'text' && (
        <>
          <button type="button" className={styles.tool} onClick={onEdit}>
            Edit
          </button>
          <select
            className={styles.tool}
            aria-label="Text size"
            value={mark.size}
            onChange={(e) => dispatch({ type: 'size', id: mark.id, size: Number(e.target.value) })}
          >
            {TEXT_SIZES.map((s) => (
              <option key={s} value={s}>
                {s} pt
              </option>
            ))}
          </select>
        </>
      )}
      {mark.kind !== 'picture' &&
        (Object.keys(INKS) as Ink[]).map((ink) => (
          <button
            key={ink}
            type="button"
            className={styles.ink}
            aria-label={ink === 'black' ? 'Black ink' : 'Blue ink'}
            aria-pressed={mark.ink === ink}
            style={{ color: css(ink) }}
            onClick={() => dispatch({ type: 'ink', id: mark.id, ink })}
          />
        ))}
      <button
        type="button"
        className={styles.tool}
        aria-label="Remove"
        onClick={() => dispatch({ type: 'remove', id: mark.id })}
      >
        <Icon name="close" />
      </button>
    </div>
  );
}
