import { Button } from '@/components/Button';
import { Status } from '@/components/Status';
import type { EngineError } from '@/platform/errors';
import { handOff } from '@/platform/handoff';
import { toolHref } from '@/platform/routes';
import styles from './ErrorNotice.module.css';

/** Failures that may pass on a second try: memory, a crash, a failed download. */
const RETRY = new Set([
  'out_of_memory',
  'engine_stopped',
  'worker_crashed',
  'engine_download',
  'font_download',
  'unexpected',
]);

interface Props {
  error: EngineError;
  /** The files the failed step was given: a password-protected one is offered to Unlock. */
  files?: readonly File[] | undefined;
  /** Runs the failed step again. */
  onRetry?: (() => void) | undefined;
}

/** An error, with the next step that helps where there is one. */
export function ErrorNotice({ error, files, onRetry }: Props) {
  const [file] = files ?? [];
  const unlock = error.code === 'password_required' && files?.length === 1 && file;
  const retry = RETRY.has(error.code) && onRetry;
  return (
    <div className={styles.notice}>
      <Status tone="error">{error.message}</Status>
      {(unlock || retry) && (
        <div className={styles.actions}>
          {unlock && (
            <a
              className={styles.link}
              href={toolHref('unlock-pdf')}
              onClick={() => handOff([file])}
            >
              Unlock it first
            </a>
          )}
          {retry && (
            <Button variant="quiet" onClick={retry}>
              Try again
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
