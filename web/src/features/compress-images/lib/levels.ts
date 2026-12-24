/** Quality and the longest side kept, per level (ADR 0017). */
export type Level = 'light' | 'recommended' | 'strong';

export interface Setting {
  quality: number;
  /** Longest side in pixels; 0 keeps the size. */
  maxSide: number;
}

export const LEVELS: Record<Level, Setting> = {
  light: { quality: 0.85, maxSide: 0 },
  recommended: { quality: 0.75, maxSide: 2560 },
  strong: { quality: 0.6, maxSide: 1600 },
};

/** The level with these values, if any. */
export function levelOf({ quality, maxSide }: Setting): Level | undefined {
  return (Object.keys(LEVELS) as Level[]).find(
    (level) => LEVELS[level].quality === quality && LEVELS[level].maxSide === maxSide,
  );
}
