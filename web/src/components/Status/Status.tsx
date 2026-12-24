import type { ReactNode } from 'react';
import { Button } from '@/components/Button';
import styles from './Status.module.css';

interface Props {
  tone: 'working' | 'error' | 'info';
  children: ReactNode;
  /** Shown as "3 of 12" and a bar. Not announced on every step: the text above is. */
  progress?: { done: number; total: number } | undefined;
  /** Offers a Cancel button, for work that can be stopped. */
  onCancel?: (() => void) | undefined;
}

/** Live-announced status line for progress, errors and notes. */
export function Status({ tone, children, progress, onCancel }: Props) {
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
      {onCancel && (
        <Button
          variant="quiet"
          className={styles.cancel}
          onClick={(event) => {
            // The status goes with the job, and Cancel with it: keep focus in
            // the action bar, on the tool's main button, usable again.
            const bar = event.currentTarget.closest('[data-action-bar]');
            onCancel();
            requestAnimationFrame(() =>
              bar
                ?.querySelector<HTMLButtonElement>('button[data-variant="primary"]:not(:disabled)')
                ?.focus(),
            );
          }}
        >
          Cancel
        </Button>
      )}
    </p>
  );
}
