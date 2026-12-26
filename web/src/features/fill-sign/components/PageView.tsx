import { type ReactNode, useEffect, useRef, useState } from 'react';
import styles from './PageView.module.css';

/** Load within this distance of the viewport. */
const NEAR = '600px';
/** Release the pixels beyond this distance; they load again on return. */
const FAR = '2400px';
/** Widest render the render engine makes. */
const MAX_PX = 1024;

interface Props {
  /** 0-based. */
  index: number;
  /** Offset from the column's top in pixels: only some pages are rendered, each placed. */
  top: number;
  /** Displayed size in points. */
  size: [number, number];
  render: (width: number, signal: AbortSignal) => Promise<ImageBitmap>;
  /** Form boxes and marks, positioned in points through `--pt`. */
  children: ReactNode;
  /** Pointer down on the page outside any mark or box. */
  onBackground: () => void;
}

/**
 * One page as a sheet: its picture, loaded only near the viewport, under an overlay where
 * `--pt` is one point of the page, so its children are laid out in page points.
 */
export function PageView({ index, top, size, render, children, onBackground }: Props) {
  const sheet = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const element = sheet.current;
    const picture = canvas.current;
    if (!element || !picture) return;
    let pending: AbortController | undefined;
    let drawn = false;
    const load = () => {
      if (pending || drawn) return;
      const controller = new AbortController();
      pending = controller;
      const width = Math.min(
        MAX_PX,
        Math.round(element.clientWidth * Math.min(globalThis.devicePixelRatio || 1, 2)),
      );
      render(width, controller.signal).then(
        (bitmap) => {
          // A newer load may hold `pending` by now: leave it to that one.
          if (pending === controller) pending = undefined;
          if (controller.signal.aborted) return bitmap.close();
          picture.width = bitmap.width;
          picture.height = bitmap.height;
          picture.getContext('2d')?.drawImage(bitmap, 0, 0);
          bitmap.close();
          drawn = true;
          setFailed(false);
        },
        () => {
          // A newer load may hold `pending` by now: leave it to that one.
          if (pending === controller) pending = undefined;
          if (!controller.signal.aborted) setFailed(true);
        },
      );
    };
    const release = () => {
      pending?.abort();
      pending = undefined;
      drawn = false;
      picture.width = 0;
      picture.height = 0;
    };
    const near = new IntersectionObserver((e) => e.some((x) => x.isIntersecting) && load(), {
      rootMargin: NEAR,
    });
    const far = new IntersectionObserver((e) => e.every((x) => !x.isIntersecting) && release(), {
      rootMargin: FAR,
    });
    near.observe(element);
    far.observe(element);
    return () => {
      near.disconnect();
      far.disconnect();
      release();
    };
  }, [render]);

  const [width, height] = size;
  return (
    <section
      ref={sheet}
      className={styles.sheet}
      aria-label={`Page ${index + 1}`}
      data-page={index}
      data-item={index}
      style={{ top, aspectRatio: `${width} / ${height}`, ['--page-width' as string]: width }}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget || e.target === canvas.current) onBackground();
      }}
    >
      <canvas ref={canvas} className={styles.picture} />
      {failed && <p className={styles.failed}>This page couldn't be shown.</p>}
      {children}
      <span className={styles.number} aria-hidden="true">
        {index + 1}
      </span>
    </section>
  );
}
