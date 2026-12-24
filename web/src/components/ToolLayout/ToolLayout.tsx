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
  /**
   * The numbered steps: what to give (over the input), then what to choose
   * (over the panel), if there is anything. The panel's main button is the
   * last step and has no number.
   */
  steps: readonly [string] | readonly [string, string];
  /** Files are being dragged over the window. */
  dropping?: boolean;
}

/**
 * Tool page. Phone: one column, input first, with the ActionBar held at the
 * bottom of the screen. Desktop: input on the left, a sticky options panel on the right.
 */
export function ToolLayout({ children, panel, steps, dropping = false }: Props) {
  return (
    <div className={styles.layout}>
      <div className={styles.input}>
        <Step n={1}>{steps[0]}</Step>
        {children}
      </div>
      <div className={styles.panel}>
        {steps[1] && <Step n={2}>{steps[1]}</Step>}
        {panel}
      </div>
      <DropOverlay active={dropping} />
    </div>
  );
}

function Step({ n, children }: { n: number; children: string }) {
  return (
    <h2 className={styles.step}>
      <span className={styles.number}>{n}</span>
      {children}
    </h2>
  );
}
