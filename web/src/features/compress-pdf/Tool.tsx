import { Button } from '@/components/Button';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { type CompressResult, compress, pageCount } from '@/engines/pdf/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, stripExtension } from '@/platform/files';
import { describeSaving } from './lib/saving';

export default function CompressPdf() {
  const job = useJob<CompressResult>();
  const input = useSingleFile({ accept: isPdf, inspect: pageCount, onChange: job.reset });
  const { file } = input;
  const ready = input.info.status === 'done';

  const run = () => {
    if (!file || !ready) return;
    job.run(async () => compress(await file.arrayBuffer()));
  };

  const { state } = job;
  return (
    <ToolLayout
      panel={
        <>
          <p>
            Removes unused data and packs the file's structure more tightly. Images, fonts and text
            are kept exactly as they are.
          </p>
          <Button variant="primary" disabled={!ready || state.status === 'running'} onClick={run}>
            Compress PDF
          </Button>
          {input.info.status === 'error' && (
            <Status tone="error">{input.info.error.message}</Status>
          )}
          {state.status === 'running' && <Status tone="working">Compressing…</Status>}
          {state.status === 'error' && <Status tone="error">{state.error.message}</Status>}
          {state.status === 'done' && (
            <ResultCard
              name={`${file ? stripExtension(file.name) : 'document'}-compressed.pdf`}
              data={state.result.data}
              mime="application/pdf"
              ms={state.ms}
              details={describeSaving(
                state.result.before,
                state.result.data.byteLength,
                state.result.smaller,
              )}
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
