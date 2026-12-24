import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Choice } from '@/components/Choice';
import { ErrorNotice } from '@/components/ErrorNotice';
import { Field } from '@/components/Field';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { pageCount, protect } from '@/engines/pdf/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';

const ACCESS = [
  { value: 'all', label: 'Anything' },
  { value: 'print', label: 'Print only' },
  { value: 'view', label: 'View only' },
] as const;
type Access = (typeof ACCESS)[number]['value'];

export default function ProtectPdf() {
  const [password, setPassword] = useState('');
  const [confirm, setConfirm] = useState('');
  const [access, setAccess] = useState<Access>('all');
  const [owner, setOwner] = useState('');
  const job = useJob<Uint8Array>();
  /** Any change to the options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };

  const input = useSingleFile({ accept: isPdf, inspect: readWith(pageCount), onChange: job.reset });
  const { file } = input;
  const limited = access !== 'all';
  const mismatch = confirm !== '' && confirm !== password;
  const sameOwner = limited && owner !== '' && owner === password;
  const ready =
    input.info.status === 'done' &&
    confirm === password &&
    (limited ? owner !== '' && !sameOwner : password !== '');

  const run = () => {
    if (!file || !ready) return;
    const options = {
      password,
      ownerPassword: limited ? owner : '',
      allow: { print: access === 'print', copy: !limited, edit: !limited },
    };
    job.run(async (call) => protect(await file.arrayBuffer(), options, call));
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Set a password']}
      dropping={input.dropping}
      panel={
        <form
          onSubmit={(e) => {
            e.preventDefault();
            run();
          }}
        >
          <Field
            label="Password to open"
            type="password"
            autoComplete="new-password"
            value={password}
            onChange={(e) => edit(setPassword)(e.currentTarget.value)}
            hint={limited ? 'Optional: leave empty to open without one.' : undefined}
          />
          <Field
            label="Repeat password"
            type="password"
            autoComplete="new-password"
            value={confirm}
            onChange={(e) => edit(setConfirm)(e.currentTarget.value)}
            error={mismatch ? "The passwords don't match." : undefined}
          />
          <Choice label="Readers can" value={access} options={ACCESS} onChange={edit(setAccess)} />
          {limited && (
            <Field
              label="Owner password"
              type="password"
              autoComplete="new-password"
              value={owner}
              onChange={(e) => edit(setOwner)(e.currentTarget.value)}
              error={sameOwner ? 'Use a different password from the one to open.' : undefined}
              hint="Lifts the limits. Viewers honour them; the encryption doesn't enforce them."
            />
          )}
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Encrypting…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={`${file ? stripExtension(file.name) : 'document'}-protected.pdf`}
                data={state.result}
                mime="application/pdf"
                ms={state.ms}
              />
            ) : (
              <Button
                type="submit"
                variant="primary"
                disabled={!ready || state.status === 'running'}
              >
                Protect
              </Button>
            )}
          </ActionBar>
        </form>
      }
    >
      <FilePicker accept=".pdf,application/pdf" label="Choose a PDF" onFiles={input.choose} />
      {input.rejected && <Status tone="info">That file isn't a PDF.</Status>}
      {input.tooLarge && <Status tone="error">{input.tooLarge}</Status>}
      <FileList items={input.items} onChange={input.clear} />
    </ToolLayout>
  );
}
