import type { ReactNode } from 'react';
import styles from './Status.module.css';

interface Props {
  tone: 'working' | 'error' | 'info';
  children: ReactNode;
  /** Shown as "3 of 12" and a bar. Not announced on every step: the text above is. */
  progress?: { done: number; total: number } | undefined;
}

/** Live-announced status line for progress, errors and notes. */
export function Status({ tone, children, progress }: Props) {
  return (
    <p className={`${styles.status} ${styles[tone]}`} role={tone === 'error' ? 'alert' : 'status'}>
      {tone === 'working' && <span className={styles.spinner} aria-hidden="true" />}
      <span className={styles.text}>{children}</span>
      {progress && (
        <>
          <span className={styles.count} aria-hidden="true">
            {progress.done} of {progress.total}
          </span>
          <span
            className={styles.bar}
            role="progressbar"
            aria-label="Progress"
            aria-valuemin={0}
            aria-valuemax={progress.total}
            aria-valuenow={progress.done}
            style={{ transform: `scaleX(${progress.total ? progress.done / progress.total : 0})` }}
          />
        </>
      )}
    </p>
  );
}
