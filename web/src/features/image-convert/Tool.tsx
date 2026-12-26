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
import { convertImages, type ImageFormat } from '@/engines/image/client';
import { useFileChecks } from '@/hooks/useFileChecks';
import { useHandoff } from '@/hooks/useHandoff';
import { useJob } from '@/hooks/useJob';
import { useWindowDrop } from '@/hooks/useWindowDrop';
import { type FileItem, isImage, toFileItems } from '@/platform/files';
import { fitting, pictureProblem } from '@/platform/limits';
import { outputNames } from '@/platform/names';

const FORMATS = [
  { value: 'jpeg', label: 'JPEG' },
  { value: 'png', label: 'PNG' },
  { value: 'webp', label: 'WebP' },
] as const;
const EXTENSIONS = { png: 'png', jpeg: 'jpg', webp: 'webp' } as const;
const QUALITIES = { high: 0.92, medium: 0.8, low: 0.6 } as const;
const QUALITY_OPTIONS = [
  { value: 'high', label: 'High' },
  { value: 'medium', label: 'Medium' },
  { value: 'low', label: 'Small file' },
] as const;

interface Output {
  name: string;
  data: Blob;
  mime: string;
  count: number;
}

export default function ImageConvert() {
  const [items, setItems] = useState<FileItem[]>([]);
  const [skipped, setSkipped] = useState(0);
  const [tooBig, setTooBig] = useState<string>();
  const [format, setFormat] = useState<ImageFormat>('jpeg');
  const [quality, setQuality] = useState<keyof typeof QUALITIES>('high');
  const job = useJob<Output>();
  const { problems, ready } = useFileChecks(items, pictureProblem);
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
    // Each image is converted by itself (several at once only as their decoding fits in memory,
    // ADR 0027), so the limit is per image.
    const { fit, problem } = fitting([], images, 'each');
    setTooBig(problem);
    edit(setItems)([...items, ...toFileItems(fit)]);
  };
  useHandoff(add);
  const dropping = useWindowDrop(add);

  const lossy = format !== 'png';
  const run = () => {
    const files = items.map((i) => i.file);
    const names = outputNames(
      files.map((f) => f.name),
      EXTENSIONS[format],
    );
    job.run(async (call) => {
      const options = lossy ? { format, names, quality: QUALITIES[quality] } : { format, names };
      const { data, mime } = await convertImages(files, options, call);
      const name = files.length > 1 ? 'images.zip' : (names[0] as string);
      return { name, data, mime, count: files.length };
    });
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Add images', 'Pick a format']}
      dropping={dropping}
      panel={
        <>
          <Choice label="Format" value={format} options={FORMATS} onChange={edit(setFormat)} />
          {lossy && (
            <Choice
              label="Quality"
              value={quality}
              options={QUALITY_OPTIONS}
              onChange={edit(setQuality)}
            />
          )}
          <p>
            {items.length === 0
              ? 'Add one or more images.'
              : `${items.length} image${items.length === 1 ? '' : 's'}. ${
                  format === 'jpeg' ? 'Transparent areas become white. ' : ''
                }Animated images keep their first frame.`}
          </p>
          <ActionBar>
            {state.status === 'running' && (
              <Status tone="working" progress={state.progress} onCancel={job.cancel}>
                Converting…
              </Status>
            )}
            {state.status === 'error' && <ErrorNotice error={state.error} onRetry={run} />}
            {state.status === 'done' ? (
              <ResultCard
                name={state.result.name}
                data={state.result.data}
                mime={state.result.mime}
                details={state.result.count > 1 ? `${state.result.count} images` : undefined}
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={items.length === 0 || !ready || state.status === 'running'}
                onClick={run}
              >
                Convert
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
    </ToolLayout>
  );
}
