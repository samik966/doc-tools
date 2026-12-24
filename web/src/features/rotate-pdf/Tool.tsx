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
import { pageCount, rotate } from '@/engines/pdf/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';
import { planRotation, type Scope } from './lib/plan';

const ANGLES = [
  { value: '1', label: '90° right' },
  { value: '2', label: '180°' },
  { value: '3', label: '90° left' },
] as const;
const SCOPES = [
  { value: 'all', label: 'All pages' },
  { value: 'some', label: 'Some pages' },
] as const;

export default function RotatePdf() {
  const [angle, setAngle] = useState<(typeof ANGLES)[number]['value']>('1');
  const [scope, setScope] = useState<Scope>('all');
  const [ranges, setRanges] = useState('');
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
  const count = input.info.status === 'done' ? input.info.result : undefined;
  const plan = count === undefined ? undefined : planRotation(Number(angle), scope, ranges, count);

  const run = () => {
    if (!file || !plan?.ok) return;
    const { turns } = plan;
    job.run(async (call) => rotate(await file.arrayBuffer(), turns, call));
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Pick the turn']}
      dropping={input.dropping}
      panel={
        <>
          <Choice label="Turn" value={angle} options={ANGLES} onChange={edit(setAngle)} />
          <Choice label="Pages" value={scope} options={SCOPES} onChange={edit(setScope)} />
          {scope === 'some' && (
            <Field
              label="Pages to turn"
              placeholder="1, 3-5"
              value={ranges}
              onChange={(e) => edit(setRanges)(e.currentTarget.value)}
              hint="Separate with commas. 5- means page 5 to the end."
              error={plan && !plan.ok && ranges.trim() ? plan.error : undefined}
            />
          )}
          <p>
            {count === undefined
              ? 'Choose a PDF to rotate.'
              : plan?.ok
                ? `Turns ${plan.pages} of ${count} page${count === 1 ? '' : 's'}.`
                : `${count} page${count === 1 ? '' : 's'}.`}
          </p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Rotating…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={`${file ? stripExtension(file.name) : 'document'}-rotated.pdf`}
                data={state.result}
                mime="application/pdf"
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={!plan?.ok || state.status === 'running'}
                onClick={run}
              >
                Rotate PDF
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
