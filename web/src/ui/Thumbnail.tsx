import { useEffect, useRef, useState } from 'react';
import styles from './Thumbnail.module.css';

interface Props {
  /** Produces the picture. Called once, when the thumbnail first nears the viewport. */
  load: () => Promise<ImageBitmap>;
  /** Width over height of the picture, to fit it before it loads. */
  aspect: number;
  /** Clockwise quarter turns, shown without loading again. */
  turns?: number;
  label: string;
}

/** Width over height of the frame every thumbnail is fitted into. */
const FRAME = 3 / 4;

/**
 * A picture drawn from an ImageBitmap without copying it (`bitmaprenderer`),
 * loaded lazily as it scrolls into view, and fitted into a fixed frame so a
 * grid of them stays even whatever their shape or turn.
 */
export function Thumbnail({ load, aspect, turns = 0, label }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [status, setStatus] = useState<'waiting' | 'done' | 'error'>('waiting');

  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    let cancelled = false;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry?.isIntersecting) return;
        observer.disconnect();
        load().then(
          (bitmap) => {
            if (cancelled) return bitmap.close();
            element.width = bitmap.width;
            element.height = bitmap.height;
            element.getContext('bitmaprenderer')?.transferFromImageBitmap(bitmap);
            setStatus('done');
          },
          () => !cancelled && setStatus('error'),
        );
      },
      { rootMargin: '400px' },
    );
    observer.observe(element);
    return () => {
      cancelled = true;
      observer.disconnect();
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
