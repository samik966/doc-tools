import styles from './Icon.module.css';

// 24 × 24 strokes, drawn for this app. Direction and actions only: no decorative icons.
const PATHS = {
  up: 'M12 19V5M5 12l7-7 7 7',
  down: 'M12 5v14M19 12l-7 7-7-7',
  left: 'M19 12H5M12 19l-7-7 7-7',
  right: 'M5 12h14M12 5l7 7-7 7',
  close: 'M6 6l12 12M18 6 6 18',
  turnLeft: 'M3 12a9 9 0 1 0 2.64-6.36L3 8M3 3v5h5',
  turnRight: 'M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5',
  restore: 'M9 14 4 9l5-5M4 9h11a5 5 0 0 1 0 10h-3',
} as const;

export type IconName = keyof typeof PATHS;

/** A stroke icon in the current text colour. Decorative: label the control that holds it. */
export function Icon({ name }: { name: IconName }) {
  return (
    <svg className={styles.icon} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d={PATHS[name]} />
    </svg>
  );
}
