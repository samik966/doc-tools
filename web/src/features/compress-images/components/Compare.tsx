import { type CSSProperties, useEffect, useState } from 'react';
import { Icon } from '@/components/Icon';
import styles from './Compare.module.css';

/**
 * The original and the compressed image on top of each other; a slider
 * moves the line between them. A native range input, so it works with a
 * pointer, a finger and the arrow keys.
 */
export function Compare({ before, after, name }: { before: Blob; after: Blob; name: string }) {
  const [urls, setUrls] = useState<[string, string]>();
  const [split, setSplit] = useState(50);
  useEffect(() => {
    const pair: [string, string] = [URL.createObjectURL(before), URL.createObjectURL(after)];
    setUrls(pair);
    return () => {
      URL.revokeObjectURL(pair[0]);
      URL.revokeObjectURL(pair[1]);
    };
  }, [before, after]);
  if (!urls) return null;

  return (
    <figure className={styles.compare}>
      <div className={styles.frame} style={{ '--split': `${split}%` } as CSSProperties}>
        <img src={urls[0]} alt={`${name}, original`} decoding="async" />
        <img className={styles.after} src={urls[1]} alt={`${name}, compressed`} decoding="async" />
        <span className={styles.line} aria-hidden="true">
          <span className={styles.handle}>
            <Icon name="left" />
            <Icon name="right" />
          </span>
        </span>
        <span className={styles.label} data-side="before" aria-hidden="true">
          Original
        </span>
        <span className={styles.label} data-side="after" aria-hidden="true">
          Compressed
        </span>
        <input
          className={styles.slider}
          type="range"
          min={0}
          max={100}
          value={split}
          aria-label="Compare original and compressed"
          aria-valuetext={`${split}% original`}
          onChange={(e) => setSplit(Number(e.target.value))}
        />
      </div>
      <figcaption className={styles.caption}>{name}</figcaption>
    </figure>
  );
}
