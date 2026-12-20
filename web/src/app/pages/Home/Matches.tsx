import { useEffect } from 'react';
import { Button } from '@/components/Button';
import { Status } from '@/components/Status';
import type { Encryption } from '@/engines/pdf/client';
import { tools } from '@/features/registry';
import { useJob } from '@/hooks/useJob';
import { formatBytes } from '@/platform/files';
import { handOff } from '@/platform/handoff';
import styles from './Home.module.css';
import { kindOf, matchTools } from './match';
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

  // A single PDF is checked for a password, which decides what can open it.
  useEffect(() => {
    if (kind !== 'pdf' || !single) return;
    void run(async () => {
      const { encryption } = await import('@/engines/pdf/client');
      return encryption(await single.arrayBuffer());
    });
  }, [kind, single, run]);

  const protection = check.state.status === 'done' ? check.state.result : undefined;
  const locked = protection === 'password' || protection === 'restricted';
  const list = kind ? matchTools(tools, kind, files.length, locked) : [];
  const total = files.reduce((sum, f) => sum + f.size, 0);

  return (
    <div className={styles.picked}>
      <p className={styles.file}>
        <strong>{single ? single.name : `${files.length} files`}</strong>, {formatBytes(total)}
      </p>
      {kind === undefined && (
        <Status tone="error">
          These files can't be used together. Choose PDFs or images, not both.
        </Status>
      )}
      {check.state.status === 'running' && <Status tone="working">Checking the PDF…</Status>}
      {protection === 'password' && (
        <Status tone="info">
          This PDF needs its password. Unlock it first to use other tools.
        </Status>
      )}
      {list.length > 0 && check.state.status !== 'running' && (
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
