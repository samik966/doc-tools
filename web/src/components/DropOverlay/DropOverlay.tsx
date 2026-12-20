import styles from './DropOverlay.module.css';

/** Outline over the window while files are dragged over it. */
export function DropOverlay({ active }: { active: boolean }) {
  if (!active) return null;
  return (
    <div className={styles.overlay} aria-hidden="true">
      Drop to open
    </div>
  );
}
