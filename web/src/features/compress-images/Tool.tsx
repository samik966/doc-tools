import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Choice } from '@/components/Choice';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { Range } from '@/components/Range';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { type CompressResult, compressImages, type ImageFormat } from '@/engines/image/client';
import { useFileChecks } from '@/hooks/useFileChecks';
import { useHandoff } from '@/hooks/useHandoff';
import { useJob } from '@/hooks/useJob';
import { useWindowDrop } from '@/hooks/useWindowDrop';
import { type FileItem, isImage, toFileItems } from '@/platform/files';
import { fitting, pictureProblem } from '@/platform/limits';
import { Compare } from './components/Compare';
import { describeImage, describeSaving } from './lib/describe';
import { LEVELS, type Level, levelOf } from './lib/levels';
import styles from './Tool.module.css';

const LEVEL_OPTIONS = [
  { value: 'light', label: 'Light' },
  { value: 'recommended', label: 'Recommended' },
  { value: 'strong', label: 'Strong' },
] as const;

const EXPLAINED: Record<Level, string> = {
  light: 'Keeps every pixel and high quality. Good for photos you will print or edit.',
  recommended:
    'Large photos are scaled to 2560 pixels on their longest side, sharp on any screen, and saved at good quality.',
  strong: 'The smallest files, for email, chat and upload limits: 1600 pixels and lower quality.',
};

const SIZES = [
  { value: '0', label: 'Keep the size' },
  { value: '3840', label: '3840 px: 4K screens' },
  { value: '2560', label: '2560 px' },
  { value: '1920', label: '1920 px: full HD' },
  { value: '1600', label: '1600 px' },
  { value: '1280', label: '1280 px: web pages' },
] as const;
type Size = (typeof SIZES)[number]['value'];

const FORMATS = [
  { value: 'same', label: 'Keep the format' },
  { value: 'jpeg', label: 'JPEG' },
  { value: 'webp', label: 'WebP' },
] as const;

const percent = (quality: number) => `${Math.round(quality * 100)}%`;

export default function CompressImages() {
  const [items, setItems] = useState<FileItem[]>([]);
  const [skipped, setSkipped] = useState(0);
  const [tooBig, setTooBig] = useState<string>();
  const [quality, setQuality] = useState(LEVELS.recommended.quality);
  const [maxSide, setMaxSide] = useState(LEVELS.recommended.maxSide);
  const [format, setFormat] = useState<ImageFormat | 'same'>('same');
  const [shown, setShown] = useState(0);
  const job = useJob<CompressResult>();
  const { problems, ready } = useFileChecks(items, pictureProblem);
  const level = levelOf({ quality, maxSide });

  /** Any change to the input or options makes an earlier result stale. */
  const edit =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      job.reset();
    };
  const choose = (next: Level) => {
    setQuality(LEVELS[next].quality);
    setMaxSide(LEVELS[next].maxSide);
    job.reset();
  };

  const add = (files: File[]) => {
    const images = files.filter(isImage);
    setSkipped(files.length - images.length);
    // Each image is compressed by itself (several at once only as their decoding fits in memory,
    // ADR 0027), so the limit is per image.
    const { fit, problem } = fitting([], images, 'each');
    setTooBig(problem);
    // Nothing added: an earlier result stays.
    if (fit.length > 0) edit(setItems)([...items, ...toFileItems(fit)]);
  };
  useHandoff(add);
  const dropping = useWindowDrop(add);

  const run = () => {
    const files = items.map((i) => i.file);
    setShown(0);
    job.run((call) =>
      compressImages(files, { format, quality, ...(maxSide > 0 && { maxSide }) }, call),
    );
  };

  const { state } = job;
  const result = state.status === 'done' ? state.result : undefined;
  const compared = result?.images[shown];
  const original = compared && items[compared.index]?.file;

  return (
    <ToolLayout
      steps={['Add images', 'Pick a compression level']}
      dropping={dropping}
      panel={
        <>
          <Choice
            label="Compression"
            value={level ?? 'custom'}
            options={LEVEL_OPTIONS}
            onChange={(next) => {
              // Only the levels are offered.
              if (next !== 'custom') choose(next);
            }}
          />
          <p>
            {level
              ? EXPLAINED[level]
              : `${maxSide > 0 ? `Scaled to ${maxSide} pixels on the longest side` : 'Kept at their size'}, saved at ${percent(quality)} quality.`}{' '}
            Location, camera and other hidden data are removed.
          </p>
          <details className={styles.more}>
            <summary>More options</summary>
            <div className={styles.options}>
              <Choice
                label="Largest side"
                value={String(maxSide) as Size}
                options={SIZES}
                onChange={(value) => edit(setMaxSide)(Number(value))}
              />
              <Range
                label="Quality"
                value={quality}
                min={0.3}
                max={0.95}
                step={0.05}
                format={percent}
                onChange={(value) => edit(setQuality)(Math.round(value * 100) / 100)}
              />
              <Choice label="Format" value={format} options={FORMATS} onChange={edit(setFormat)} />
              <p className={styles.note}>
                {format === 'same'
                  ? "PNG stays PNG: below 85% quality it is reduced to at most 256 colours where that doesn't show, as on most screenshots and drawings; otherwise it keeps every pixel. Animated WebP and PNG are kept as they are, at their size. GIF, AVIF and HEIC become JPEG; an animation keeps its first frame."
                  : format === 'jpeg'
                    ? 'Transparent areas become white; an animation keeps its first frame.'
                    : 'WebP keeps transparency and is usually the smallest; an animation keeps its first frame.'}
              </p>
            </div>
          </details>
          <ActionBar>
            {state.status === 'running' && (
              <Status tone="working" progress={state.progress} onCancel={job.cancel}>
                Compressing…
              </Status>
            )}
            {state.status === 'error' && <ErrorNotice error={state.error} onRetry={run} />}
            {result ? (
              result.zip ? (
                <ResultCard
                  name="images.zip"
                  data={result.zip}
                  mime="application/zip"
                  details={describeSaving(result.images)}
                  {...(state.status === 'done' && { ms: state.ms })}
                />
              ) : (
                result.images[0] && (
                  <ResultCard
                    name={result.images[0].name}
                    data={result.images[0].data}
                    mime={result.images[0].mime}
                    details={describeSaving(result.images)}
                    {...(state.status === 'done' && { ms: state.ms })}
                  />
                )
              )
            ) : (
              <Button
                variant="primary"
                disabled={items.length === 0 || !ready || state.status === 'running'}
                onClick={run}
              >
                Compress
              </Button>
            )}
          </ActionBar>
        </>
      }
    >
      {result && compared && original ? (
        <>
          <Compare
            key={compared.index}
            before={original}
            after={compared.data}
            name={compared.name}
          />
          {result.failed.length > 0 && (
            <Status tone="error">
              {result.failed.length === 1
                ? `${result.failed[0]?.message} The other images are done.`
                : `${result.failed.length} images couldn't be compressed; the others are done.`}
              {result.failed.length > 1 &&
                result.failed.map((f) => (
                  <span key={f.name} className={styles.failure}>
                    {f.message}
                  </span>
                ))}
            </Status>
          )}
          <ul className={styles.results} aria-label="Compressed images">
            {result.images.map((image, i) => (
              <li key={image.index}>
                <button
                  type="button"
                  className={styles.result}
                  aria-pressed={i === shown}
                  onClick={() => setShown(i)}
                >
                  <span className={styles.name}>{image.name}</span>
                  <span className={styles.meta}>{describeImage(image)}</span>
                </button>
              </li>
            ))}
          </ul>
          <Button onClick={job.reset}>Change images or options</Button>
        </>
      ) : (
        <>
          <FilePicker
            accept="image/*,.heic,.heif"
            multiple
            label="Choose images"
            hint="JPG, PNG, WebP, GIF, AVIF…"
            onFiles={add}
            limit="each"
          />
          {tooBig && <Status tone="error">{tooBig}</Status>}
          {skipped > 0 && (
            <Status tone="info">
              Skipped {skipped} file{skipped > 1 ? 's' : ''} that{' '}
              {skipped > 1 ? "aren't images" : "isn't an image"}.
            </Status>
          )}
          <FileList items={items} onChange={edit(setItems)} problems={problems} />
        </>
      )}
    </ToolLayout>
  );
}
