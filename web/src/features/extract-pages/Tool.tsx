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
import { pageCount, split } from '@/engines/pdf/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';
import { type Mode, planPages } from './lib/plan';

const MODES = [
  { value: 'keep', label: 'Keep pages' },
  { value: 'delete', label: 'Delete pages' },
] as const;

export default function ExtractPages() {
  const [mode, setMode] = useState<Mode>('keep');
  // One entry per mode: switching mode must never turn "keep" pages into "delete" pages.
  const [entries, setEntries] = useState<Record<Mode, string>>({ keep: '', delete: '' });
  const ranges = entries[mode];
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
  const base = file ? stripExtension(file.name) : 'document';
  const count = input.info.status === 'done' ? input.info.result : undefined;
  const plan = count === undefined ? undefined : planPages(mode, ranges, count);
  const name = `${base}-${mode === 'keep' ? 'extracted' : 'edited'}.pdf`;

  const run = () => {
    if (!file || !plan?.ok) return;
    const { pages } = plan;
    job.run(async (call) => (await split(await file.arrayBuffer(), [pages], [name], call)).data);
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Pick the pages']}
      dropping={input.dropping}
      panel={
        <>
          <Choice label="Pages to" value={mode} options={MODES} onChange={edit(setMode)} />
          <Field
            label={mode === 'keep' ? 'Pages to keep' : 'Pages to delete'}
            placeholder={mode === 'keep' ? '1, 3-5' : '2, 7-'}
            value={ranges}
            onChange={(e) => {
              const value = e.currentTarget.value;
              edit(setEntries)({ ...entries, [mode]: value });
            }}
            hint={
              mode === 'keep'
                ? 'The new file follows the order you type.'
                : 'Separate with commas. 5- means page 5 to the end.'
            }
            error={plan && !plan.ok && ranges.trim() ? plan.error : undefined}
          />
          <p>
            {count === undefined
              ? 'Choose a PDF.'
              : plan?.ok
                ? `The new file has ${plan.pages.length} of ${count} page${count === 1 ? '' : 's'}.`
                : `${count} page${count === 1 ? '' : 's'}.`}
          </p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Working…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard name={name} data={state.result} mime="application/pdf" ms={state.ms} />
            ) : (
              <Button
                variant="primary"
                disabled={!plan?.ok || state.status === 'running'}
                onClick={run}
              >
                {mode === 'keep' ? 'Extract pages' : 'Delete pages'}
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
