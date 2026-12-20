import { useMemo } from 'react';
import { Button } from '@/components/Button';
import { formatBytes, saveFile, shareFile } from '@/platform/files';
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

/** The finished file: download it, or hand it to another app where the device can share files. */
export function ResultCard({ name, data, mime, ms, details }: Props) {
  // canShare looks only at the name and type, so an empty file answers it without copying the result.
  const canShare = useMemo(
    () => navigator.canShare?.({ files: [new File([], name, { type: mime })] }) ?? false,
    [name, mime],
  );
  // The bytes are wrapped only when the user asks for them.
  const toFile = () =>
    new File([data instanceof Blob ? data : (data as Uint8Array<ArrayBuffer>)], name, {
      type: mime,
    });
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
      <div className={styles.actions}>
        {canShare && (
          <Button
            variant="secondary"
            onClick={() => {
              const file = toFile();
              shareFile(file).catch(() => saveFile(file, name));
            }}
          >
            Share
          </Button>
        )}
        <Button
          variant={canShare ? 'secondary' : 'primary'}
          onClick={() => saveFile(toFile(), name)}
        >
          Download
        </Button>
      </div>
    </section>
  );
}
