import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { type ConvertReport, convert } from '@/engines/docx/client';
import { compress } from '@/engines/pdf/client';
import { type JobCall, useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { DOCX_ACCEPT, isDocx, stripExtension } from '@/platform/files';
import { checkDocx } from './lib/check';
import { describeDifferences, describePages } from './lib/report';

interface Result {
  data: Uint8Array;
  report: ConvertReport;
}

/** Lay the document out, then pack the PDF's streams with the PDF engine. */
async function toPdf(file: File, call: JobCall): Promise<Result> {
  const { data, report } = await convert(await file.arrayBuffer(), call);
  const packed = await compress(data.buffer as ArrayBuffer, undefined, call);
  return { data: packed.data, report };
}

export default function WordToPdf() {
  const job = useJob<Result>();
  const input = useSingleFile({ accept: isDocx, inspect: checkDocx, onChange: job.reset });
  const { file } = input;

  const run = () => {
    if (file) job.run((call) => toPdf(file, call));
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a Word document', 'Convert it']}
      dropping={input.dropping}
      panel={
        <>
          <p>
            Lays out the text, styles and page setup of a .docx file and writes a PDF whose text can
            be selected and searched. Fonts are embedded.
          </p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Converting…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' ? (
              <>
                {describeDifferences(state.result.report).map((note) => (
                  <Status key={note} tone="info">
                    {note}
                  </Status>
                ))}
                <ResultCard
                  name={`${file ? stripExtension(file.name) : 'document'}.pdf`}
                  data={state.result.data}
                  mime="application/pdf"
                  ms={state.ms}
                  details={describePages(state.result.report)}
                />
              </>
            ) : (
              <Button
                variant="primary"
                disabled={input.info.status !== 'done' || state.status === 'running'}
                onClick={run}
              >
                Convert to PDF
              </Button>
            )}
          </ActionBar>
        </>
      }
    >
      <FilePicker accept={DOCX_ACCEPT} label="Choose a Word document" onFiles={input.choose} />
      {input.rejected && <Status tone="info">That file isn't a Word document (.docx).</Status>}
      {input.tooLarge && <Status tone="error">{input.tooLarge}</Status>}
      <FileList items={input.items} onChange={input.clear} />
    </ToolLayout>
  );
}
