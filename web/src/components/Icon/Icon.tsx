import styles from './Icon.module.css';

/** A sheet with a folded corner, under several tool icons. */
const PAGE = 'M6 2.5h8.5L19 7v14.5H6z M14.5 2.5V7H19';

// 24 × 24 strokes, drawn for this app: direction, actions, and one per tool.
const PATHS = {
  up: 'M12 19V5M5 12l7-7 7 7',
  down: 'M12 5v14M19 12l-7 7-7-7',
  left: 'M19 12H5M12 19l-7-7 7-7',
  right: 'M5 12h14M12 5l7 7-7 7',
  close: 'M6 6l12 12M18 6 6 18',
  turnLeft: 'M3 12a9 9 0 1 0 2.64-6.36L3 8M3 3v5h5',
  turnRight: 'M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5',
  restore: 'M9 14 4 9l5-5M4 9h11a5 5 0 0 1 0 10h-3',
  // Marks Fill & Sign places.
  text: 'M5 6V4h14v2M12 4v16M9 20h6',
  date: 'M4 6h16v15H4zM4 10h16M8 3v5M16 3v5',
  tick: 'M4 12.5l5 5L20 6.5',
  pen: 'M15 4l5 5L9 20H4v-5zM12.5 6.5l5 5',
  newPen: 'M13 6l5 5-9 9H4v-5zM10.5 8.5l5 5M19 2v6M16 5h6',
  // Tools.
  merge: 'M6 3v4a6 6 0 0 0 6 6 6 6 0 0 0 6-6V3M12 13v8M9 18l3 3 3-3',
  split:
    'M12 3v5M12 8c0 4-6 5-6 9v4M12 8c0 4 6 5 6 9v4M3.5 18.5 6 21l2.5-2.5M15.5 18.5 18 21l2.5-2.5',
  pages: 'M4 4h6.5v6.5H4zM13.5 4H20v6.5h-6.5zM4 13.5h6.5V20H4zM13.5 13.5H20V20h-6.5z',
  extract: `${PAGE}M9.5 14.5l2 2 4-4.5`,
  pictures: 'M8 3h13v11H8zM5 7H3v14h14v-3M8 11l3-3 3 3 2-2 5 5',
  pictureToPage: `${PAGE}M9 18l2.5-3.5 2 2.5 1.5-1.5L17 18M10 11h.01`,
  pageToPicture: 'M3 5h18v14H3zM3 16l5-5 4 4 3-3 6 6M15.5 9.5h.01',
  textPage: `${PAGE}M9 11h6M9 14h6M9 17h3M15 15.5v4`,
  typeset: `${PAGE}M9 18.5l3-7.5 3 7.5M10.2 16h3.6`,
  lock: 'M5 11h14v10H5zM8 11V7a4 4 0 0 1 8 0v4M12 15v2',
  unlock: 'M5 11h14v10H5zM8 11V7a4 4 0 0 1 7.6-1.7M12 15v2',
  numbers: `${PAGE}M10.5 12l-1 6M14 12l-1 6M8.5 14h6.5M8 16h6.5`,
  sign: 'M3 20c3-1 4-4 6-4s1 3 3 3 3-2 4-2 2 2 5 2M14 3.5l3 3-7.5 7.5H6.5v-3z',
  stamp: 'M12 3s-6 6.5-6 11a6 6 0 0 0 12 0c0-4.5-6-11-6-11z',
  compress: 'M12 2v6M9 5l3 3 3-3M12 22v-6M9 19l3-3 3 3M4 12h16',
  shrinkPicture:
    'M3 3l5 5M8 4v4H4M21 3l-5 5M16 4v4h4M3 21l5-5M8 20v-4H4M21 21l-5-5M16 20v-4h4M10.5 10.5h3v3h-3z',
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
