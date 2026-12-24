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
import { type ImageFormat, pageSizes, toImages } from '@/engines/render/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';
import { planImages, type Selection } from './lib/plan';

const FORMATS = [
  { value: 'png', label: 'PNG' },
  { value: 'jpeg', label: 'JPEG' },
  { value: 'webp', label: 'WebP' },
] as const;
const EXTENSIONS = { png: 'png', jpeg: 'jpg', webp: 'webp' } as const;
const RESOLUTIONS = [
  { value: '72', label: 'Screen, 72 dpi' },
  { value: '150', label: 'Standard, 150 dpi' },
  { value: '300', label: 'Print, 300 dpi' },
] as const;
const SELECTIONS = [
  { value: 'all', label: 'All pages' },
  { value: 'some', label: 'Choose pages' },
] as const;
/** For JPEG and WebP: visually lossless for documents. */
const QUALITY = 0.92;

interface Output {
  name: string;
  data: Blob;
  mime: string;
  count: number;
}

export default function PdfToImage() {
  const [format, setFormat] = useState<ImageFormat>('png');
  const [dpi, setDpi] = useState<(typeof RESOLUTIONS)[number]['value']>('150');
  const [selection, setSelection] = useState<Selection>('all');
  const [ranges, setRanges] = useState('');
  const job = useJob<Output>();
  /** Any change to the options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };

  const input = useSingleFile({ accept: isPdf, inspect: readWith(pageSizes), onChange: job.reset });
  const { file } = input;
  const base = file ? stripExtension(file.name) : 'document';
  const sizes = input.info.status === 'done' ? input.info.result : undefined;
  const plan = sizes
    ? planImages(selection, ranges, sizes, Number(dpi), EXTENSIONS[format], base)
    : undefined;

  const run = () => {
    if (!file || !plan?.ok) return;
    const { pages, names } = plan;
    job.run(async (call) => {
      const options = { format, dpi: Number(dpi), pages, names, quality: QUALITY };
      const { data, mime } = await toImages(await file.arrayBuffer(), options, call);
      const name = pages.length > 1 ? `${base}-images.zip` : (names[0] as string);
      return { name, data, mime, count: pages.length };
    });
  };

  /** An empty selection isn't an error yet. */
  const error = plan && !plan.ok && (selection === 'all' || ranges.trim()) ? plan.error : undefined;
  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Pick a format and resolution']}
      dropping={input.dropping}
      panel={
        <>
          <Choice label="Format" value={format} options={FORMATS} onChange={edit(setFormat)} />
          <Choice label="Resolution" value={dpi} options={RESOLUTIONS} onChange={edit(setDpi)} />
          <Choice
            label="Pages"
            value={selection}
            options={SELECTIONS}
            onChange={edit(setSelection)}
          />
          {selection === 'some' && (
            <Field
              label="Pages to save"
              placeholder="1-3, 5"
              value={ranges}
              onChange={(e) => edit(setRanges)(e.currentTarget.value)}
              hint="Separate with commas. 5- means page 5 to the end."
            />
          )}
          <p>
            {!sizes
              ? 'Choose a PDF to convert.'
              : plan?.ok
                ? `Saves ${plan.pages.length} image${plan.pages.length === 1 ? '' : 's'}, ${plan.first.width} × ${plan.first.height} pixels${plan.pages.length === 1 ? '' : ' for the first'}.`
                : `${sizes.length} page${sizes.length === 1 ? '' : 's'}.`}
          </p>
          {error && <Status tone="error">{error}</Status>}
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" progress={state.progress} onCancel={job.cancel}>
                Rendering pages…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={state.result.name}
                data={state.result.data}
                mime={state.result.mime}
                details={state.result.count > 1 ? `${state.result.count} images` : undefined}
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={!plan?.ok || state.status === 'running'}
                onClick={run}
              >
                Convert to images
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
