import { useId } from 'react';
import styles from './Range.module.css';

interface Props {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  /** The value as shown beside the label and read out, e.g. "80%". */
  format: (value: number) => string;
  onChange: (value: number) => void;
}

/** A labelled native slider that shows its value. */
export function Range({ label, value, min, max, step, format, onChange }: Props) {
  const id = useId();
  return (
    <div className={styles.range}>
      <label htmlFor={id} className={styles.label}>
        <span>{label}</span>
        <output htmlFor={id} className={styles.value}>
          {format(value)}
        </output>
      </label>
      <input
        id={id}
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-valuetext={format(value)}
        onChange={(e) => onChange(Number(e.target.value))}
      />
    </div>
  );
}
