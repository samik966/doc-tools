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
import { needsShaping, pageCount, type WatermarkOptions, watermark } from '@/engines/pdf/client';
import { shape } from '@/engines/shape/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';

const LAYOUTS = [
  { value: 'diagonal', label: 'Diagonal' },
  { value: 'horizontal', label: 'Horizontal' },
] as const;
const OPACITIES = [
  { value: '0.15', label: 'Light' },
  { value: '0.3', label: 'Medium' },
  { value: '0.5', label: 'Strong' },
] as const;
const MAX_LENGTH = 100;

export default function WatermarkPdf() {
  const [text, setText] = useState('CONFIDENTIAL');
  const [layout, setLayout] = useState<(typeof LAYOUTS)[number]['value']>('diagonal');
  const [opacity, setOpacity] = useState<(typeof OPACITIES)[number]['value']>('0.3');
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
  const ready = count !== undefined && text.trim() !== '';

  const run = () => {
    if (!file || !ready) return;
    const options: WatermarkOptions = {
      text: text.trim(),
      opacity: Number(opacity),
      diagonal: layout === 'diagonal',
    };
    job.run(async (call) => {
      // Scripts that need shaping go through the shape engine first (ADR 0021).
      if (await needsShaping(options.text))
        options.shaped = await shape([options.text], true, call);
      return watermark(await file.arrayBuffer(), options, call);
    });
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Write the watermark']}
      dropping={input.dropping}
      panel={
        <>
          <Field
            label="Watermark text"
            value={text}
            maxLength={MAX_LENGTH}
            onChange={(e) => edit(setText)(e.currentTarget.value)}
            hint="Letters in most scripts, Chinese, Japanese and Korean included, digits and symbols."
          />
          <Choice label="Layout" value={layout} options={LAYOUTS} onChange={edit(setLayout)} />
          <Choice label="Opacity" value={opacity} options={OPACITIES} onChange={edit(setOpacity)} />
          <p>
            {count === undefined
              ? 'Choose a PDF to watermark.'
              : `Sized to fit each of ${count} page${count === 1 ? '' : 's'}.`}
          </p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Adding watermark…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={`${file ? stripExtension(file.name) : 'document'}-watermarked.pdf`}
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
                Add watermark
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
