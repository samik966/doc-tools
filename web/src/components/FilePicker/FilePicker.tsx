import { type DragEvent, useId, useRef, useState } from 'react';
import styles from './FilePicker.module.css';

interface Props {
  /** `accept` attribute, e.g. ".pdf,application/pdf". */
  accept: string;
  multiple?: boolean;
  label: string;
  hint?: string;
  onFiles: (files: File[]) => void;
}

/** Drop zone that is also a keyboard-accessible file picker. */
export function FilePicker({ accept, multiple = false, label, hint, onFiles }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const hintId = useId();

  const take = (list: FileList | null) => {
    if (list?.length) onFiles(multiple ? [...list] : [...list].slice(0, 1));
  };
  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    setOver(false);
    take(e.dataTransfer.files);
  };

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: drop target only; keyboard and screen-reader users use the inner <button>.
    <div
      className={`${styles.zone} ${over ? styles.over : ''}`}
      onDragOver={(e) => {
        e.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={onDrop}
    >
      <button
        type="button"
        className={styles.button}
        aria-describedby={hint ? hintId : undefined}
        onClick={() => input.current?.click()}
      >
        <span className={styles.label}>{label}</span>
        {hint && (
          <span id={hintId} className={styles.hint}>
            {hint}
          </span>
        )}
        <span className={styles.drop}>
          or drop {multiple ? 'files' : 'a file'} anywhere on this page
        </span>
      </button>
      <input
        ref={input}
        type="file"
        accept={accept}
        multiple={multiple}
        hidden
        onChange={(e) => {
          take(e.currentTarget.files);
          e.currentTarget.value = ''; // allow picking the same file again
        }}
      />
    </div>
  );
}
