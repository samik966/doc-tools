import type { ReactNode } from 'react';
import styles from './Status.module.css';

interface Props {
  tone: 'working' | 'error' | 'info';
  children: ReactNode;
}

/** Live-announced status line for progress, errors and notes. */
export function Status({ tone, children }: Props) {
  return (
    <p className={`${styles.status} ${styles[tone]}`} role={tone === 'error' ? 'alert' : 'status'}>
      {tone === 'working' && <span className={styles.spinner} aria-hidden="true" />}
      {children}
    </p>
  );
}
