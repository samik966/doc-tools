import { createContext, useContext } from 'react';
import { Button } from '@/components/Button';
import { Status } from '@/components/Status';
import { type EngineError, retryable } from '@/platform/errors';
import { handOff } from '@/platform/handoff';
import styles from './ErrorNotice.module.css';

/**
 * Link to the tool that opens password-protected PDFs, if there is one
 * besides the current tool. The app shell provides it: shared components
 * don't know which tools exist.
 */
export const UnlockHref = createContext<string | undefined>(undefined);

interface Props {
  error: EngineError;
  /** The file the failed step was given: a password-protected one is offered to Unlock. */
  file?: File | undefined;
  /** Runs the failed step again. */
  onRetry?: (() => void) | undefined;
}

/** An error, with the next step that helps where there is one. */
export function ErrorNotice({ error, file, onRetry }: Props) {
  const unlockHref = useContext(UnlockHref);
  const unlock = error.code === 'password_required' && file && unlockHref;
  const retry = retryable(error) && onRetry;
  return (
    <div className={styles.notice}>
      <Status tone="error">{error.message}</Status>
      {(unlock || retry) && (
        <div className={styles.actions}>
          {unlock && (
            <a className={styles.link} href={unlockHref} onClick={() => handOff([file])}>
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
