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
import {
  type CompressResult,
  compress,
  type PictureOptions,
  pageCount,
} from '@/engines/pdf/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, stripExtension } from '@/platform/files';
import { describeSaving } from './lib/saving';

type Pictures = 'keep' | 'good' | 'smallest';

const PICTURES = [
  { value: 'keep', label: 'Keep exactly' },
  { value: 'good', label: 'Good quality' },
  { value: 'smallest', label: 'Smallest file' },
] as const satisfies readonly { value: Pictures; label: string }[];

/** Resolution kept and JPEG quality for each level (ADR 0012). */
const LEVELS: Record<Exclude<Pictures, 'keep'>, PictureOptions> = {
  good: { ppi: 150, quality: 0.8 },
  smallest: { ppi: 96, quality: 0.6 },
};

const EXPLAINED: Record<Pictures, string> = {
  keep: "Removes unused data and packs the file's structure more tightly. Images, fonts and text are kept exactly as they are.",
  good: 'Also scales pictures down to the size they are shown at and saves them as JPEG: sharp on screen and printed at home. Text and drawings stay exactly as they are.',
  smallest:
    'Also scales pictures down further and saves them as lighter JPEGs: for email and upload limits. Text and drawings stay exactly as they are.',
};

export default function CompressPdf() {
  const [pictures, setPictures] = useState<Pictures>('keep');
  const job = useJob<CompressResult>();
  const input = useSingleFile({ accept: isPdf, inspect: pageCount, onChange: job.reset });
  const { file } = input;
  const ready = input.info.status === 'done';

  const run = () => {
    if (!file || !ready) return;
    const level = pictures === 'keep' ? undefined : LEVELS[pictures];
    job.run(async (progress) => compress(await file.arrayBuffer(), level, progress));
  };

  const { state } = job;
  return (
    <ToolLayout
      dropping={input.dropping}
      panel={
        <>
          <Choice
            label="Pictures"
            value={pictures}
            options={PICTURES}
            onChange={(value) => {
              setPictures(value);
              job.reset();
            }}
          />
          <p>{EXPLAINED[pictures]}</p>
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice
                error={input.info.error}
                files={input.file && [input.file]}
                onRetry={input.recheck}
              />
            )}
            {state.status === 'running' && (
              <Status tone="working" progress={state.progress}>
                {state.progress ? 'Compressing pictures…' : 'Compressing…'}
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} files={input.file && [input.file]} onRetry={run} />
            )}
            {state.status === 'done' ? (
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
            ) : (
              <Button
                variant="primary"
                disabled={!ready || state.status === 'running'}
                onClick={run}
              >
                Compress PDF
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
