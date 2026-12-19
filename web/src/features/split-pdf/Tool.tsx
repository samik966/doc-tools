import { useState } from 'react';
import { pageCount, split } from '@/engines/pdf/client';
import { isPdf, stripExtension } from '@/platform/files';
import {
  Button,
  Choice,
  Field,
  type FileItem,
  FileList,
  FilePicker,
  ResultCard,
  Status,
  ToolLayout,
  toFileItems,
  useJob,
} from '@/ui';
import { type Mode, planSplit } from './plan';

const MODES = [
  { value: 'every', label: 'Every N pages' },
  { value: 'ranges', label: 'Page ranges' },
] as const;

interface Output {
  name: string;
  data: Uint8Array;
  files: number;
}

export default function SplitPdf() {
  const [items, setItems] = useState<FileItem[]>([]);
  const [notPdf, setNotPdf] = useState(false);
  const [mode, setMode] = useState<Mode>('every');
  const [every, setEvery] = useState('1');
  const [ranges, setRanges] = useState('');
  const pages = useJob<number>();
  const job = useJob<Output>();
  /** Any change to the options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };

  const file = items[0]?.file;
  const base = file ? stripExtension(file.name) : 'document';
  const count = pages.state.status === 'done' ? pages.state.result : undefined;
  const plan =
    count === undefined
      ? undefined
      : planSplit(mode, mode === 'every' ? every : ranges, count, base);

  const choose = (files: File[]) => {
    const picked = files[0];
    setNotPdf(picked !== undefined && !isPdf(picked));
    if (!picked || !isPdf(picked)) return;
    setItems(toFileItems([picked]));
    job.reset();
    pages.run(async () => pageCount(await picked.arrayBuffer()));
  };
  const clear = (next: FileItem[]) => {
    setItems(next);
    job.reset();
    pages.reset();
  };
  const run = () => {
    if (!file || !plan?.ok) return;
    const { groups, names } = plan;
    job.run(async () => {
      const data = await split(await file.arrayBuffer(), groups, names);
      const name = groups.length === 1 ? (names[0] ?? `${base}.pdf`) : `${base}-split.zip`;
      return { name, data, files: groups.length };
    });
  };

  const { state } = job;
  return (
    <ToolLayout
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
          <Button
            variant="primary"
            disabled={!plan?.ok || state.status === 'running'}
            onClick={run}
          >
            Split PDF
          </Button>
          {pages.state.status === 'error' && (
            <Status tone="error">{pages.state.error.message}</Status>
          )}
          {state.status === 'running' && <Status tone="working">Splitting…</Status>}
          {state.status === 'error' && <Status tone="error">{state.error.message}</Status>}
          {state.status === 'done' && (
            <ResultCard
              name={state.result.name}
              data={state.result.data}
              mime={state.result.files === 1 ? 'application/pdf' : 'application/zip'}
              details={state.result.files > 1 ? `${state.result.files} PDFs` : undefined}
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
        onFiles={choose}
      />
      {notPdf && <Status tone="info">That file isn't a PDF.</Status>}
      <FileList items={items} onChange={clear} />
    </ToolLayout>
  );
}
