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

/** "62 ms" under a second, "1.4 s" from there. */
function formatDuration(ms: number): string {
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;
}

export function ResultCard({ name, data, mime, ms, details }: Props) {
  const meta = [formatBytes(data instanceof Blob ? data.size : data.byteLength), details]
    .filter(Boolean)
    .join(', ');
  return (
    <section className={styles.card} aria-label="Result">
      <div className={styles.text}>
        {ms !== undefined && <span className={styles.done}>Done in {formatDuration(ms)}</span>}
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
