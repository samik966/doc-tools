import type { ReactNode } from 'react';
import styles from './ToolLayout.module.css';

interface Props {
  /** Input area: file picker, file list. */
  children: ReactNode;
  /** Options, the run button and the result. */
  panel: ReactNode;
}

/** Two-column tool page: input on the left, a sticky action panel on the right. */
export function ToolLayout({ children, panel }: Props) {
  return (
    <div className={styles.layout}>
      <div>{children}</div>
      <aside className={styles.panel}>{panel}</aside>
    </div>
  );
}
