import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ErrorNotice } from '@/components/ErrorNotice';
import { Field } from '@/components/Field';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { encryption, unlock } from '@/engines/pdf/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, stripExtension } from '@/platform/files';

export default function UnlockPdf() {
  const [password, setPassword] = useState('');
  const job = useJob<Uint8Array>();
  const input = useSingleFile({
    accept: isPdf,
    inspect: encryption,
    onChange: () => {
      setPassword('');
      job.reset();
    },
  });
  const { file } = input;
  const kind = input.info.status === 'done' ? input.info.result : undefined;
  const ready = kind === 'restricted' || (kind === 'password' && password !== '');

  const run = () => {
    if (!file || !ready) return;
    job.run(async () => unlock(await file.arrayBuffer(), kind === 'password' ? password : ''));
  };

  const { state } = job;
  return (
    <ToolLayout
      dropping={input.dropping}
      panel={
        <>
          {kind === undefined && <p>Choose a PDF to unlock.</p>}
          {kind === 'none' && <Status tone="info">This PDF isn't protected.</Status>}
          {kind === 'unsupported' && (
            <Status tone="error">
              This PDF uses an encryption method that isn't supported. Open it in the app that made
              it and save a copy without a password.
            </Status>
          )}
          {kind === 'restricted' && (
            <p>It opens without a password but limits printing, copying or editing.</p>
          )}
          {kind === 'password' && (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                run();
              }}
            >
              <Field
                label="Password"
                type="password"
                autoComplete="off"
                value={password}
                onChange={(e) => {
                  setPassword(e.currentTarget.value);
                  job.reset();
                }}
                hint="The password that opens the file, or its owner password."
              />
            </form>
          )}
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice
                error={input.info.error}
                files={input.file && [input.file]}
                onRetry={input.recheck}
              />
            )}
            {state.status === 'running' && <Status tone="working">Unlocking…</Status>}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} files={input.file && [input.file]} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={`${file ? stripExtension(file.name) : 'document'}-unlocked.pdf`}
                data={state.result}
                mime="application/pdf"
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={!ready || state.status === 'running'}
                onClick={run}
              >
                {kind === 'restricted' ? 'Remove limits' : 'Unlock'}
              </Button>
            )}
          </ActionBar>
        </>
      }
    >
      <FilePicker accept=".pdf,application/pdf" label="Choose a PDF" onFiles={input.choose} />
      {input.rejected && <Status tone="info">That file isn't a PDF.</Status>}
      {input.tooLarge && <Status tone="error">{input.tooLarge}</Status>}
      <FileList items={input.items} onChange={input.clear} />
    </ToolLayout>
  );
}
