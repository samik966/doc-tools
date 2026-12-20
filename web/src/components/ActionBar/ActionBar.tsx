import type { ReactNode } from 'react';
import styles from './ActionBar.module.css';

/**
 * The tool's main action, its status and then its result. On phones it stays
 * in view at the bottom of the screen; on desktop it ends the options panel.
 */
export function ActionBar({ children }: { children: ReactNode }) {
  return <div className={styles.bar}>{children}</div>;
}
