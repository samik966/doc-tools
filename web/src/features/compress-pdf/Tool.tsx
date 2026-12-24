import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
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
import { isPdf, readWith, stripExtension } from '@/platform/files';
import { describePictures, describeSaving } from './lib/saving';
import styles from './Tool.module.css';

type Level = 'light' | 'recommended' | 'strong';

const LEVEL_OPTIONS = [
  { value: 'light', label: 'Light' },
  { value: 'recommended', label: 'Recommended' },
  { value: 'strong', label: 'Strong' },
] as const satisfies readonly { value: Level; label: string }[];

/** Resolution kept and JPEG quality for each level (ADR 0014). */
const LEVELS: Record<Level, PictureOptions> = {
  light: { ppi: 220, quality: 0.85 },
  recommended: { ppi: 150, quality: 0.8 },
  strong: { ppi: 96, quality: 0.6 },
};

const EXPLAINED: Record<Level, string> = {
  light:
    'Pictures stay sharp in print: only those stored far larger than they are shown get smaller.',
  recommended:
    'Pictures are scaled to the size they are shown at: sharp on screen and printed at home.',
  strong: 'The smallest file, for email and upload limits. Pictures may look soft when zoomed in.',
};

export default function CompressPdf() {
  const [level, setLevel] = useState<Level>('recommended');
  const [keepPictures, setKeepPictures] = useState(false);
  const job = useJob<CompressResult>();
  const input = useSingleFile({ accept: isPdf, inspect: readWith(pageCount), onChange: job.reset });
  const { file } = input;
  const ready = input.info.status === 'done';

  const run = (chosen = level) => {
    if (!file || !ready) return;
    const pictures = keepPictures ? undefined : LEVELS[chosen];
    job.run(async (call) => compress(await file.arrayBuffer(), pictures, call));
  };

  const { state } = job;
  const done = state.status === 'done' ? state : undefined;
  const result = done?.result;
  // Strong can only help where pictures were looked at and some can shrink.
  const strongMayHelp =
    result && level !== 'strong' && !keepPictures && (result.pictures?.found ?? 0) > 0;
  return (
    <ToolLayout
      dropping={input.dropping}
      panel={
        <>
          <Choice
            label="Compression"
            value={level}
            options={LEVEL_OPTIONS}
            onChange={(value) => {
              setLevel(value);
              job.reset();
            }}
          />
          <p>
            {keepPictures
              ? "Removes unused data and packs the file's structure more tightly. Pictures, fonts and text are kept exactly as they are."
              : `${EXPLAINED[level]} Text, fonts and drawings stay exactly as they are.`}
          </p>
          <details className={styles.more}>
            <summary>More options</summary>
            <Checkbox
              label="Keep pictures exactly"
              checked={keepPictures}
              onChange={(checked) => {
                setKeepPictures(checked);
                job.reset();
              }}
            />
          </details>
          {result && <p>{describePictures(result)}</p>}
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={input.file} onRetry={input.recheck} />
            )}
            {state.status === 'running' && (
              <Status tone="working" progress={state.progress} onCancel={job.cancel}>
                {state.progress ? 'Compressing pictures…' : 'Compressing…'}
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={() => run()} />
            )}
            {done && result ? (
              <>
                <ResultCard
                  ms={done.ms}
                  name={`${file ? stripExtension(file.name) : 'document'}-compressed.pdf`}
                  data={result.data}
                  mime="application/pdf"
                  details={describeSaving(result.before, result.data.byteLength, result.smaller)}
                />
                {strongMayHelp && (
                  <Button
                    onClick={() => {
                      setLevel('strong');
                      run('strong');
                    }}
                  >
                    Try Strong
                  </Button>
                )}
              </>
            ) : (
              <Button
                variant="primary"
                disabled={!ready || state.status === 'running'}
                onClick={() => run()}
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
