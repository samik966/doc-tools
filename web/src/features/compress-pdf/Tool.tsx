import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { Choice } from '@/components/Choice';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { Range } from '@/components/Range';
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
/** A level, or the resolution and quality picked under More options. */
type Setting = Level | 'custom';

const LEVEL_OPTIONS = [
  { value: 'light', label: 'Light' },
  { value: 'recommended', label: 'Recommended' },
  { value: 'strong', label: 'Strong' },
] as const satisfies readonly { value: Level; label: string }[];

/** Resolution kept and JPEG quality for each level (ADR 0014). */
const LEVELS: Record<Level, PictureOptions> = {
  light: { ppi: 220, quality: 0.85, shrinkOnly: true },
  recommended: { ppi: 150, quality: 0.8 },
  strong: { ppi: 96, quality: 0.6 },
};

const EXPLAINED: Record<Level, string> = {
  light: 'Pictures stay sharp in print: only those stored larger than they are shown get smaller.',
  recommended:
    'Pictures are scaled to the size they are shown at: sharp on screen and printed at home.',
  strong: 'The smallest file, for email and upload limits. Pictures may look soft when zoomed in.',
};

const RESOLUTIONS = [
  { value: '72', label: '72 ppi: screen only' },
  { value: '96', label: '96 ppi' },
  { value: '150', label: '150 ppi: screen and home printing' },
  { value: '220', label: '220 ppi' },
  { value: '300', label: '300 ppi: professional print' },
] as const;
type Resolution = (typeof RESOLUTIONS)[number]['value'];

const percent = (quality: number) => `${Math.round(quality * 100)}%`;

export default function CompressPdf() {
  const [setting, setSetting] = useState<Setting>('recommended');
  const [ppi, setPpi] = useState(LEVELS.recommended.ppi);
  const [quality, setQuality] = useState(LEVELS.recommended.quality);
  const [gray, setGray] = useState(false);
  const [keepPictures, setKeepPictures] = useState(false);
  const job = useJob<CompressResult>();
  const input = useSingleFile({ accept: isPdf, inspect: readWith(pageCount), onChange: job.reset });
  const { file } = input;
  const ready = input.info.status === 'done';

  /** Any change to the options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };
  const chooseLevel = (level: Level) => {
    setSetting(level);
    setPpi(LEVELS[level].ppi);
    setQuality(LEVELS[level].quality);
    job.reset();
  };
  /** Resolution or quality changed by hand: the level that has them, or custom. */
  const tune = (next: { ppi: number; quality: number }) => {
    setPpi(next.ppi);
    setQuality(next.quality);
    const level = LEVEL_OPTIONS.find(
      ({ value }) => LEVELS[value].ppi === next.ppi && LEVELS[value].quality === next.quality,
    );
    setSetting(level?.value ?? 'custom');
    job.reset();
  };

  const options = (chosen: Setting): PictureOptions | undefined => {
    if (keepPictures) return undefined;
    const base = chosen === 'custom' ? { ppi, quality } : LEVELS[chosen];
    return gray ? { ...base, gray } : base;
  };
  const run = (chosen: Setting = setting) => {
    if (!file || !ready) return;
    const pictures = options(chosen);
    job.run(async (call) => compress(await file.arrayBuffer(), pictures, call));
  };

  const { state } = job;
  const done = state.status === 'done' ? state : undefined;
  const result = done?.result;
  // Strong can only help where pictures were looked at, and asks for no more than chosen.
  const strongMayHelp =
    result &&
    !keepPictures &&
    (result.pictures?.found ?? 0) > 0 &&
    ppi >= LEVELS.strong.ppi &&
    quality >= LEVELS.strong.quality &&
    (ppi > LEVELS.strong.ppi || quality > LEVELS.strong.quality);
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Pick a compression level']}
      dropping={input.dropping}
      panel={
        <>
          <Choice
            label="Compression"
            value={keepPictures ? 'custom' : setting}
            options={LEVEL_OPTIONS}
            onChange={(level) => {
              // Only the levels are offered.
              if (level === 'custom') return;
              setKeepPictures(false);
              chooseLevel(level);
            }}
          />
          <p>
            {keepPictures
              ? "Removes unused data and packs the file's structure more tightly. Pictures, fonts and text are kept exactly as they are."
              : `${
                  setting === 'custom'
                    ? `Pictures keep ${ppi} pixels per inch of the size they are shown at, saved at ${percent(quality)} quality.`
                    : gray && setting === 'light'
                      ? 'Pictures stay sharp in print.'
                      : EXPLAINED[setting]
                }${gray ? ' Colour pictures turn black and white.' : ''} Text, fonts and drawings stay exactly as they are.`}
          </p>
          <details className={styles.more}>
            <summary>More options</summary>
            <fieldset className={styles.options} disabled={keepPictures}>
              <Choice
                label="Picture resolution"
                value={String(ppi) as Resolution}
                options={RESOLUTIONS}
                onChange={(value) => tune({ ppi: Number(value), quality })}
              />
              <Range
                label="Picture quality"
                value={quality}
                min={0.3}
                max={0.95}
                step={0.05}
                format={percent}
                onChange={(value) => tune({ ppi, quality: Math.round(value * 100) / 100 })}
              />
              <Checkbox
                label="Pictures in black and white"
                checked={gray}
                onChange={edit(setGray)}
              />
            </fieldset>
            <Checkbox
              label="Keep pictures exactly"
              checked={keepPictures}
              onChange={edit(setKeepPictures)}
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
                      chooseLevel('strong');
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
