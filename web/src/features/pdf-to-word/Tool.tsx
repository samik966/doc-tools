import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { type ConvertResult, check, convert } from '@/engines/pdf-docx/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';
import { describeDifferences, describePages } from './lib/report';

const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

export default function PdfToWord() {
  const job = useJob<ConvertResult>();
  // Opening the PDF finds a damaged or protected file before converting.
  const input = useSingleFile({ accept: isPdf, inspect: readWith(check), onChange: job.reset });
  const { file } = input;

  const run = () => {
    if (file) job.run(async (call) => convert(await file.arrayBuffer(), call));
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Convert it']}
      dropping={input.dropping}
      panel={
        <>
          <p>
            Rebuilds the PDF's text as editable paragraphs and headings, in reading order, with its
            fonts, sizes, colours and page setup. Columns are read one after the other.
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
                  name={`${file ? stripExtension(file.name) : 'document'}.docx`}
                  data={state.result.data}
                  mime={DOCX_MIME}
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
                Convert to Word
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
