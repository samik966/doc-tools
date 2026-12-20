import type { ReactNode } from 'react';
import { DropOverlay } from '@/components/DropOverlay';
import styles from './ToolLayout.module.css';

interface Props {
  /** Input area: file picker, file list. */
  children: ReactNode;
  /**
   * Options, then the ActionBar. The bar stays at the bottom of a phone screen
   * only as a direct child of the panel, or of a `<form>` directly inside it.
   */
  panel: ReactNode;
  /** Files are being dragged over the window. */
  dropping?: boolean;
}

/**
 * Tool page. Phone: one column, input first, with the ActionBar held at the
 * bottom of the screen. Desktop: input on the left, a sticky options panel on the right.
 */
export function ToolLayout({ children, panel, dropping = false }: Props) {
  return (
    <div className={styles.layout}>
      <div className={styles.input}>{children}</div>
      <div className={styles.panel}>{panel}</div>
      <DropOverlay active={dropping} />
    </div>
  );
}
