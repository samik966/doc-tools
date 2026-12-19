import { useState } from 'react';
import { pageCount, watermark } from '@/engines/pdf/client';
import { isPdf, stripExtension } from '@/platform/files';
import {
  Button,
  Choice,
  Field,
  FileList,
  FilePicker,
  ResultCard,
  Status,
  ToolLayout,
  useJob,
  useSingleFile,
} from '@/ui';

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

  const input = useSingleFile({ accept: isPdf, inspect: pageCount, onChange: job.reset });
  const { file } = input;
  const count = input.info.status === 'done' ? input.info.result : undefined;
  const ready = count !== undefined && text.trim() !== '';

  const run = () => {
    if (!file || !ready) return;
    const options = {
      text: text.trim(),
      opacity: Number(opacity),
      diagonal: layout === 'diagonal',
    };
    job.run(async () => watermark(await file.arrayBuffer(), options));
  };

  const { state } = job;
  return (
    <ToolLayout
      panel={
        <>
          <Field
            label="Watermark text"
            value={text}
            maxLength={MAX_LENGTH}
            onChange={(e) => edit(setText)(e.currentTarget.value)}
            hint="Latin letters, digits and common symbols."
          />
          <Choice label="Layout" value={layout} options={LAYOUTS} onChange={edit(setLayout)} />
          <Choice label="Opacity" value={opacity} options={OPACITIES} onChange={edit(setOpacity)} />
          <p>
            {count === undefined
              ? 'Choose a PDF to watermark.'
              : `Sized to fit each of ${count} page${count === 1 ? '' : 's'}.`}
          </p>
          <Button variant="primary" disabled={!ready || state.status === 'running'} onClick={run}>
            Add watermark
          </Button>
          {input.info.status === 'error' && (
            <Status tone="error">{input.info.error.message}</Status>
          )}
          {state.status === 'running' && <Status tone="working">Adding watermark…</Status>}
          {state.status === 'error' && <Status tone="error">{state.error.message}</Status>}
          {state.status === 'done' && (
            <ResultCard
              name={`${file ? stripExtension(file.name) : 'document'}-watermarked.pdf`}
              data={state.result}
              mime="application/pdf"
              ms={state.ms}
            />
          )}
        </>
      }
    >
      <FilePicker
        accept=".pdf,application/pdf"
        label="Choose a PDF"
        hint="or drop it here · it stays on this device"
        onFiles={input.choose}
      />
      {input.rejected && <Status tone="info">That file isn't a PDF.</Status>}
      <FileList items={input.items} onChange={input.clear} />
    </ToolLayout>
  );
}
