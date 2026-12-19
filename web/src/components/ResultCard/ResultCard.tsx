import { Button } from '@/components/Button';
import { formatBytes, saveFile } from '@/platform/files';
import styles from './ResultCard.module.css';

interface Props {
  name: string;
  /** A Blob is downloaded as is, without a copy. */
  data: Uint8Array | Blob;
  mime: string;
  /** Processing time, shown to make the "done on your device" speed visible. */
  ms?: number;
  details?: string | undefined;
}

export function ResultCard({ name, data, mime, ms, details }: Props) {
  const meta = [
    formatBytes(data instanceof Blob ? data.size : data.byteLength),
    details,
    ms !== undefined && `done in ${Math.round(ms)} ms`,
  ]
    .filter(Boolean)
    .join(' · ');
  return (
    <section className={styles.card} aria-label="Result">
      <div className={styles.text}>
        <strong className={styles.name}>{name}</strong>
        <span className={styles.meta}>{meta}</span>
      </div>
      <Button
        variant="secondary"
        onClick={() =>
          saveFile(
            new Blob([data instanceof Blob ? data : (data as Uint8Array<ArrayBuffer>)], {
              type: mime,
            }),
            name,
          )
        }
      >
        Download
      </Button>
    </section>
  );
}
