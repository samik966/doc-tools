import { useState } from 'react';
import { pageCount, rotate } from '@/engines/pdf/client';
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
import { planRotation, type Scope } from './plan';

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
  const [items, setItems] = useState<FileItem[]>([]);
  const [notPdf, setNotPdf] = useState(false);
  const [angle, setAngle] = useState<(typeof ANGLES)[number]['value']>('1');
  const [scope, setScope] = useState<Scope>('all');
  const [ranges, setRanges] = useState('');
  const pages = useJob<number>();
  const job = useJob<Uint8Array>();
  /** Any change to the options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };

  const file = items[0]?.file;
  const count = pages.state.status === 'done' ? pages.state.result : undefined;
  const plan = count === undefined ? undefined : planRotation(Number(angle), scope, ranges, count);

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
    const { turns } = plan;
    job.run(async () => rotate(await file.arrayBuffer(), turns));
  };

  const { state } = job;
  return (
    <ToolLayout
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
          <Button
            variant="primary"
            disabled={!plan?.ok || state.status === 'running'}
            onClick={run}
          >
            Rotate PDF
          </Button>
          {pages.state.status === 'error' && (
            <Status tone="error">{pages.state.error.message}</Status>
          )}
          {state.status === 'running' && <Status tone="working">Rotating…</Status>}
          {state.status === 'error' && <Status tone="error">{state.error.message}</Status>}
          {state.status === 'done' && (
            <ResultCard
              name={`${file ? stripExtension(file.name) : 'document'}-rotated.pdf`}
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
        onFiles={choose}
      />
      {notPdf && <Status tone="info">That file isn't a PDF.</Status>}
      <FileList items={items} onChange={clear} />
    </ToolLayout>
  );
}
