import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Choice } from '@/components/Choice';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { imagesToPdf, type PageLayout } from '@/engines/pdf/client';
import { useFileChecks } from '@/hooks/useFileChecks';
import { useHandoff } from '@/hooks/useHandoff';
import { useJob } from '@/hooks/useJob';
import { useWindowDrop } from '@/hooks/useWindowDrop';
import { type FileItem, isImage, stripExtension, toFileItems } from '@/platform/files';
import { fitting } from '@/platform/limits';
import { checkPicture } from './check';

const PAPERS = {
  fit: undefined,
  a4: [595.28, 841.89],
  letter: [612, 792],
} as const satisfies Record<string, PageLayout['paper']>;
const PAPER_OPTIONS = [
  { value: 'fit', label: 'Fit image' },
  { value: 'a4', label: 'A4' },
  { value: 'letter', label: 'Letter' },
] as const;
const MARGINS = { none: 0, small: 18, large: 36 } as const;
const MARGIN_OPTIONS = [
  { value: 'none', label: 'None' },
  { value: 'small', label: 'Small' },
  { value: 'large', label: 'Large' },
] as const;

export default function ImagesToPdf() {
  const [items, setItems] = useState<FileItem[]>([]);
  const [skipped, setSkipped] = useState(0);
  const [tooBig, setTooBig] = useState<string>();
  const [paper, setPaper] = useState<keyof typeof PAPERS>('a4');
  const [margin, setMargin] = useState<keyof typeof MARGINS>('none');
  const job = useJob<Uint8Array>();
  const { problems, ready } = useFileChecks(items, checkPicture);
  /** Any change to the input or options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };

  const add = (files: File[]) => {
    const images = files.filter(isImage);
    setSkipped(files.length - images.length);
    const { fit, problem } = fitting(
      items.map((item) => item.file),
      images,
      'total',
    );
    setTooBig(problem);
    edit(setItems)([...items, ...toFileItems(fit)]);
  };
  useHandoff(add);
  const dropping = useWindowDrop(add);

  const run = () => {
    const layout: PageLayout = { margin: MARGINS[margin] };
    const size = PAPERS[paper];
    if (size) layout.paper = size;
    job.run(async (call) =>
      imagesToPdf(await Promise.all(items.map((i) => i.file.arrayBuffer())), layout, call),
    );
  };
  const first = items[0]?.file;
  const name = items.length === 1 && first ? `${stripExtension(first.name)}.pdf` : 'images.pdf';

  const { state } = job;
  return (
    <ToolLayout
      steps={['Add images in order', 'Set up the pages']}
      dropping={dropping}
      panel={
        <>
          <Choice
            label="Page size"
            value={paper}
            options={PAPER_OPTIONS}
            onChange={edit(setPaper)}
          />
          <Choice
            label="Margin"
            value={margin}
            options={MARGIN_OPTIONS}
            onChange={edit(setMargin)}
          />
          <p>
            {items.length === 0
              ? 'Add one or more images. Drag or use the arrows to set the order.'
              : `${items.length} image${items.length === 1 ? '' : 's'}, one per page, in the order shown.`}
          </p>
          <ActionBar>
            {state.status === 'running' && (
              <Status tone="working" progress={state.progress} onCancel={job.cancel}>
                Creating PDF…
              </Status>
            )}
            {state.status === 'error' && <ErrorNotice error={state.error} onRetry={run} />}
            {state.status === 'done' ? (
              <ResultCard name={name} data={state.result} mime="application/pdf" ms={state.ms} />
            ) : (
              <Button
                variant="primary"
                disabled={items.length === 0 || !ready || state.status === 'running'}
                onClick={run}
              >
                Create PDF
              </Button>
            )}
          </ActionBar>
        </>
      }
    >
      <FilePicker
        accept="image/*,.heic,.heif"
        multiple
        label="Choose images"
        hint="JPG, PNG, WebP, GIF…"
        onFiles={add}
      />
      {tooBig && <Status tone="error">{tooBig}</Status>}
      {skipped > 0 && (
        <Status tone="info">
          Skipped {skipped} file{skipped > 1 ? 's' : ''} that{' '}
          {skipped > 1 ? "aren't images" : "isn't an image"}.
        </Status>
      )}
      <FileList items={items} onChange={edit(setItems)} problems={problems} reorderable />
    </ToolLayout>
  );
}
