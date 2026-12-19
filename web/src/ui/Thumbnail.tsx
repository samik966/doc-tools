import { useEffect, useRef, useState } from 'react';
import styles from './Thumbnail.module.css';

interface Props {
  /**
   * Produces the picture. Called when the thumbnail nears the viewport, again
   * after it was released; the signal aborts when it leaves before loading.
   */
  load: (signal: AbortSignal) => Promise<ImageBitmap>;
  /** Width over height of the picture, to fit it before it loads. */
  aspect: number;
  /** Clockwise quarter turns, shown without loading again. */
  turns?: number;
  label: string;
}

/** Width over height of the frame every thumbnail is fitted into. */
const FRAME = 3 / 4;
/** Load within this distance of the viewport. */
const NEAR = '400px';
/** Release the pixels beyond this distance; they load again on return. */
const FAR = '1600px';

type Status = 'waiting' | 'done' | 'error';

/** Drop a canvas's pixels: a zero-size canvas has no backing store. */
function release(element: HTMLCanvasElement) {
  element.width = 0;
  element.height = 0;
}

/**
 * A picture drawn from an ImageBitmap onto a 2D canvas, then closed. (A
 * `bitmaprenderer` canvas would avoid that copy, but Chromium keeps its
 * memory after release: +2.3 GB over 1,500 thumbnails, against +36 MB.) It is
 * fitted into a fixed frame so a grid of them stays even whatever their shape
 * or turn. Only thumbnails near the viewport hold pixels, so memory stays
 * bounded however long the grid is.
 */
export function Thumbnail({ load, aspect, turns = 0, label }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [status, setStatus] = useState<Status>('waiting');

  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    let current: Status = 'waiting';
    const set = (next: Status) => {
      current = next;
      setStatus(next);
    };
    let pending: AbortController | undefined;
    let near = false;
    let disposed = false;

    const start = () => {
      if (pending || current !== 'waiting' || disposed) return;
      const controller = new AbortController();
      pending = controller;
      const settle = () => {
        if (pending === controller) pending = undefined;
      };
      load(controller.signal).then(
        (bitmap) => {
          settle();
          if (disposed) return bitmap.close();
          element.width = bitmap.width;
          element.height = bitmap.height;
          element.getContext('2d')?.drawImage(bitmap, 0, 0);
          bitmap.close();
          set('done');
        },
        (error: unknown) => {
          settle();
          if (disposed) return;
          const code = (error as { code?: unknown } | null)?.code;
          if (code !== 'cancelled') set('error');
          else if (near) start(); // Back in view before the cancel landed.
        },
      );
    };
    const nearby = new IntersectionObserver(
      ([entry]) => {
        near = entry?.isIntersecting ?? false;
        if (near) start();
        else pending?.abort(); // Dropped if still queued; drawn if already rendering.
      },
      { rootMargin: NEAR },
    );
    const far = new IntersectionObserver(
      ([entry]) => {
        if (entry?.isIntersecting || current !== 'done') return;
        release(element);
        set('waiting');
      },
      { rootMargin: FAR },
    );
    nearby.observe(element);
    far.observe(element);
    return () => {
      disposed = true;
      nearby.disconnect();
      far.disconnect();
      pending?.abort();
      release(element);
      setStatus('waiting');
    };
  }, [load]);

  const quarter = turns % 2 === 1;
  // Fit the turned picture into the frame, then size the canvas before its turn.
  const shown = quarter ? 1 / aspect : aspect;
  const shownWidth = shown >= FRAME ? 1 : shown / FRAME; // as a share of the frame's width
  const width = quarter ? shownWidth / shown : shownWidth;
  return (
    <div className={styles.frame} style={{ aspectRatio: FRAME }} data-status={status}>
      <canvas
        ref={canvas}
        role="img"
        aria-label={label}
        className={styles.picture}
        style={{
          aspectRatio: aspect,
          width: `${width * 100}%`,
          transform: `translate(-50%, -50%) rotate(${turns * 90}deg)`,
        }}
      />
    </div>
  );
}
