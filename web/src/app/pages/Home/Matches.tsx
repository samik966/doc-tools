import { useCallback, useEffect } from 'react';
import { Button } from '@/components/Button';
import { ErrorNotice } from '@/components/ErrorNotice';
import { Status } from '@/components/Status';
import type { Encryption } from '@/engines/pdf/client';
import { tools } from '@/features/registry';
import { useJob } from '@/hooks/useJob';
import { UNSUPPORTED_ENCRYPTION } from '@/platform/errors';
import { formatBytes } from '@/platform/files';
import { handOff } from '@/platform/handoff';
import { tooLarge } from '@/platform/limits';
import styles from './Home.module.css';
import { hasUnsupported, kindOf, matchTools } from './match';
import { ToolList } from './ToolList';

interface Props {
  files: File[];
  onClear: () => void;
}

/** What can be done with the picked files: matching tools, each opening with the files loaded. */
export function Matches({ files, onClear }: Props) {
  const kind = kindOf(files);
  const single = files.length === 1 ? files[0] : undefined;
  const check = useJob<Encryption>();
  const { run } = check;

  // A file too large on its own goes to no tool, and isn't read.
  const large = files.map((file) => tooLarge([file])).find(Boolean);
  const largeTogether = !large && tooLarge(files) !== undefined;

  const checkPdf = useCallback(
    (pdf: File) =>
      run(async () => {
        const { encryption } = await import('@/engines/pdf/client');
        return encryption(await pdf.arrayBuffer());
      }),
    [run],
  );
  // A single PDF is checked for a password, which decides what can open it.
  useEffect(() => {
    if (kind === 'pdf' && single && !large) void checkPdf(single);
  }, [kind, single, large, checkPdf]);

  const { state } = check;
  const result = state.status === 'done' ? state.result : undefined;
  const protection = result === 'password' || result === 'restricted' ? result : undefined;
  // Offer nothing until a single PDF is checked, or when it can't be opened at all.
  const blocked =
    state.status === 'running' || state.status === 'error' || result === 'unsupported';
  const list =
    kind && !blocked && !large
      ? matchTools(tools, kind, files.length, protection, largeTogether)
      : [];
  const total = files.reduce((sum, f) => sum + f.size, 0);

  return (
    <div className={styles.picked}>
      <p className={styles.file}>
        <strong>{single ? single.name : `${files.length} files`}</strong>, {formatBytes(total)}
      </p>
      {kind === undefined && (
        <Status tone="error">
          {hasUnsupported(files)
            ? 'Only PDFs, images and Word documents can be opened here.'
            : "Different kinds of file can't be used together. Choose one kind."}
        </Status>
      )}
      {large && <Status tone="error">{large}</Status>}
      {largeTogether && (
        <Status tone="info">
          {tooLarge(files)}
          {list.length > 0 && ' Tools that take them one at a time are still offered.'}
        </Status>
      )}
      {state.status === 'running' && <Status tone="working">Checking the PDF…</Status>}
      {state.status === 'error' && (
        <ErrorNotice error={state.error} onRetry={() => single && void checkPdf(single)} />
      )}
      {result === 'unsupported' && <Status tone="error">{UNSUPPORTED_ENCRYPTION}</Status>}
      {protection === 'password' && (
        <Status tone="info">
          This PDF needs its password. Unlock it first to use other tools.
        </Status>
      )}
      {list.length > 0 && (
        <>
          <h2 className={styles.ask}>What do you want to do?</h2>
          <ToolList tools={list} onOpen={() => handOff(files)} />
        </>
      )}
      <Button variant="quiet" onClick={onClear}>
        Choose other files
      </Button>
    </div>
  );
}
