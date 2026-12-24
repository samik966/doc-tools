import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { merge } from '@/engines/pdf/client';
import { useFileChecks } from '@/hooks/useFileChecks';
import { useHandoff } from '@/hooks/useHandoff';
import { useJob } from '@/hooks/useJob';
import { useWindowDrop } from '@/hooks/useWindowDrop';
import { type FileItem, isPdf, toFileItems } from '@/platform/files';
import { fitting } from '@/platform/limits';
import { checkPdf } from './check';
import styles from './Tool.module.css';

export default function MergePdf() {
  const [items, setItems] = useState<FileItem[]>([]);
  const [skipped, setSkipped] = useState(0);
  const [tooBig, setTooBig] = useState<string>();
  const job = useJob<Uint8Array>();
  const { problems, ready } = useFileChecks(items, checkPdf);

  const update = (next: FileItem[]) => {
    setItems(next);
    job.reset();
  };
  const add = (files: File[]) => {
    const pdfs = files.filter(isPdf);
    setSkipped(files.length - pdfs.length);
    const { fit, problem } = fitting(
      items.map((item) => item.file),
      pdfs,
      'total',
    );
    setTooBig(problem);
    update([...items, ...toFileItems(fit)]);
  };
  useHandoff(add);
  const dropping = useWindowDrop(add);

  const run = () =>
    job.run(async (call) =>
      merge(await Promise.all(items.map((item) => item.file.arrayBuffer())), call),
    );

  const { state } = job;
  return (
    <ToolLayout
      steps={['Add PDFs in order', 'Merge them']}
      dropping={dropping}
      panel={
        <>
          <p>
            {items.length < 2
              ? 'Add at least two PDFs. Drag or use the arrows to set the order.'
              : `${items.length} files will be merged in the order shown.`}
          </p>
          <ActionBar>
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Merging…
              </Status>
            )}
            {state.status === 'error' && <ErrorNotice error={state.error} onRetry={run} />}
            {state.status === 'done' ? (
              <ResultCard
                name="merged.pdf"
                data={state.result}
                mime="application/pdf"
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={items.length < 2 || !ready || state.status === 'running'}
                onClick={run}
              >
                Merge PDFs
              </Button>
            )}
          </ActionBar>
          <p className={styles.note}>Bookmarks and form fields aren't carried over yet.</p>
        </>
      }
    >
      <FilePicker accept=".pdf,application/pdf" multiple label="Choose PDF files" onFiles={add} />
      {tooBig && <Status tone="error">{tooBig}</Status>}
      {skipped > 0 && (
        <Status tone="info">
          Skipped {skipped} file{skipped > 1 ? 's' : ''} that {skipped > 1 ? "aren't" : "isn't"} a
          PDF.
        </Status>
      )}
      <FileList items={items} onChange={update} reorderable problems={problems} />
    </ToolLayout>
  );
}
