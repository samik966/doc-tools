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
import {
  needsShaping,
  type PageNumberOptions,
  pageCount,
  pageNumbers,
  pageTexts,
} from '@/engines/pdf/client';
import { shape } from '@/engines/shape/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';
import { planNumbers } from './lib/plan';

const FORMATS = [
  { value: '{n}', label: '1' },
  { value: '{n} of {total}', label: '1 of 9' },
  { value: 'Page {n}', label: 'Page 1' },
  { value: 'Page {n} of {total}', label: 'Page 1 of 9' },
  { value: 'custom', label: 'Custom' },
] as const;
const EDGES = [
  { value: 'bottom', label: 'Bottom' },
  { value: 'top', label: 'Top' },
] as const;
const ALIGNS = [
  { value: 'left', label: 'Left' },
  { value: 'center', label: 'Center' },
  { value: 'right', label: 'Right' },
] as const;
const SIZES = [
  { value: '9', label: 'Small' },
  { value: '11', label: 'Medium' },
  { value: '14', label: 'Large' },
] as const;
/** Distance from the page edges, in points (about 1 cm). */
const MARGIN = 28;
const MAX_FORMAT = 60;

export default function PageNumbers() {
  const [format, setFormat] = useState<(typeof FORMATS)[number]['value']>('{n}');
  const [custom, setCustom] = useState('Page {n} of {total}');
  const [edge, setEdge] = useState<(typeof EDGES)[number]['value']>('bottom');
  const [align, setAlign] = useState<(typeof ALIGNS)[number]['value']>('center');
  const [size, setSize] = useState<(typeof SIZES)[number]['value']>('11');
  const [fromPage, setFromPage] = useState('1');
  const [startAt, setStartAt] = useState('1');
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
  const plan = count === undefined ? undefined : planNumbers(fromPage, startAt, count);
  const template = format === 'custom' ? custom.trim() : format;
  const formatError = template.includes('{n}') ? undefined : 'Include {n} for the page number.';

  const run = () => {
    if (!file || count === undefined || !plan?.ok || formatError) return;
    const options: PageNumberOptions = {
      template,
      position: `${edge}-${align}`,
      start: plan.start,
      firstPage: plan.firstPage,
      size: Number(size),
      margin: MARGIN,
    };
    job.run(async (call) => {
      // Scripts that need shaping go through the shape engine first (ADR 0021).
      if (await needsShaping(template)) {
        const texts = await pageTexts(template, plan.start, plan.firstPage, count);
        options.shaped = await shape(texts, false, call);
      }
      return pageNumbers(await file.arrayBuffer(), options, call);
    });
  };

  const { state } = job;
  const errorFor = (field: 'from' | 'start') =>
    plan && !plan.ok && plan.field === field ? plan.error : undefined;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Place the numbers']}
      dropping={input.dropping}
      panel={
        <>
          <Choice label="Format" value={format} options={FORMATS} onChange={edit(setFormat)} />
          {format === 'custom' && (
            <Field
              label="Custom format"
              value={custom}
              maxLength={MAX_FORMAT}
              onChange={(e) => edit(setCustom)(e.currentTarget.value)}
              hint="{n} is the page number, {total} the page count. Text in most scripts, Chinese, Japanese and Korean included."
              error={formatError}
            />
          )}
          <Choice label="Edge" value={edge} options={EDGES} onChange={edit(setEdge)} />
          <Choice label="Alignment" value={align} options={ALIGNS} onChange={edit(setAlign)} />
          <Choice label="Size" value={size} options={SIZES} onChange={edit(setSize)} />
          <Field
            label="Number from page"
            inputMode="numeric"
            value={fromPage}
            onChange={(e) => edit(setFromPage)(e.currentTarget.value)}
            hint="Pages before it stay unnumbered, e.g. a cover."
            error={errorFor('from')}
          />
          <Field
            label="First number"
            inputMode="numeric"
            value={startAt}
            onChange={(e) => edit(setStartAt)(e.currentTarget.value)}
            error={errorFor('start')}
          />
          <p>
            {count === undefined
              ? 'Choose a PDF to number.'
              : plan?.ok
                ? `Numbers ${plan.pages} of ${count} page${count === 1 ? '' : 's'}.`
                : `${count} page${count === 1 ? '' : 's'}.`}
          </p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Numbering…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <ResultCard
                name={`${file ? stripExtension(file.name) : 'document'}-numbered.pdf`}
                data={state.result}
                mime="application/pdf"
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={!plan?.ok || formatError !== undefined || state.status === 'running'}
                onClick={run}
              >
                Add page numbers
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
