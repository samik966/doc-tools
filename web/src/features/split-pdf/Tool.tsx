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
import { type Mode, planSplit } from './lib/plan';

const MODES = [
  { value: 'every', label: 'Every N pages' },
  { value: 'ranges', label: 'Page ranges' },
] as const;

interface Output {
  name: string;
  data: Uint8Array;
  zipped: boolean;
  files: number;
}

export default function SplitPdf() {
  const [mode, setMode] = useState<Mode>('every');
  const [every, setEvery] = useState('1');
  const [ranges, setRanges] = useState('');
  const job = useJob<Output>();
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
  const plan =
    count === undefined
      ? undefined
      : planSplit(mode, mode === 'every' ? every : ranges, count, base);

  const run = () => {
    if (!file || !plan?.ok) return;
    const { groups, names } = plan;
    job.run(async (call) => {
      const { data, zipped } = await split(await file.arrayBuffer(), groups, names, call);
      return {
        name: zipped ? `${base}-split.zip` : (names[0] as string),
        data,
        zipped,
        files: groups.length,
      };
    });
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Pick how to split it']}
      dropping={input.dropping}
      panel={
        <>
          <Choice label="Split" value={mode} options={MODES} onChange={edit(setMode)} />
          {mode === 'every' ? (
            <Field
              label="Pages per file"
              type="number"
              min={1}
              inputMode="numeric"
              value={every}
              onChange={(e) => edit(setEvery)(e.currentTarget.value)}
              error={plan && !plan.ok ? plan.error : undefined}
            />
          ) : (
            <Field
              label="Ranges, one file each"
              placeholder="1-3, 4, 5-"
              value={ranges}
              onChange={(e) => edit(setRanges)(e.currentTarget.value)}
              hint="Separate with commas. 5- means page 5 to the end."
              error={plan && !plan.ok && ranges.trim() ? plan.error : undefined}
            />
          )}
          <p>
            {count === undefined
              ? 'Choose a PDF to split.'
              : plan?.ok
                ? `Creates ${plan.groups.length} file${plan.groups.length === 1 ? '' : 's'} from ${count} page${count === 1 ? '' : 's'}.`
                : `${count} page${count === 1 ? '' : 's'}.`}
          </p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Splitting…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={state.result.name}
                data={state.result.data}
                mime={state.result.zipped ? 'application/zip' : 'application/pdf'}
                details={state.result.zipped ? `${state.result.files} PDFs` : undefined}
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={!plan?.ok || state.status === 'running'}
                onClick={run}
              >
                Split PDF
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
