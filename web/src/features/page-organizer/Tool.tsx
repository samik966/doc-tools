import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import { organize } from '@/engines/pdf/client';
import { openDocument, type RenderDocument } from '@/engines/render/client';
import { useJob } from '@/hooks/useJob';
import { useSingleFile } from '@/hooks/useSingleFile';
import { EngineError } from '@/platform/errors';
import { isPdf, stripExtension } from '@/platform/files';
import { type Drag, PageCard } from './components/PageCard';
import { type Edit, edit, output, unchanged } from './lib/pages';
import styles from './Tool.module.css';

/** Thumbnail width in pixels: the card's CSS width at up to 2× density. */
const THUMBNAIL_PX = Math.round(160 * Math.min(globalThis.devicePixelRatio || 1, 2));

const missing = () => Promise.reject(new EngineError('bad_request', 'No such page.'));

/** Opens `file` in the render engine while it is chosen; closes it after. `reopen` tries again after an error. */
function useRenderDocument(file: File | undefined) {
  const [doc, setDoc] = useState<RenderDocument>();
  const [error, setError] = useState<EngineError>();
  // A new object for each attempt, so reopening the same file runs the effect again.
  const [attempt, setAttempt] = useState<{ file: File }>();
  useEffect(() => setAttempt(file && { file }), [file]);
  useEffect(() => {
    setDoc(undefined);
    setError(undefined);
    const file = attempt?.file;
    if (!file) return;
    let opened: RenderDocument | undefined;
    let cancelled = false;
    openDocument(file).then(
      (d) => {
        if (cancelled) return d.close();
        opened = d;
        setDoc(d);
      },
      (e: unknown) => !cancelled && setError(EngineError.from(e)),
    );
    return () => {
      cancelled = true;
      opened?.close();
    };
  }, [attempt]);
  const reopen = () => setAttempt(file && { file });
  return { doc, error, reopen };
}

export default function PageOrganizer() {
  const [list, dispatchEdit] = useReducer(edit, []);
  const job = useJob<Uint8Array>();
  const input = useSingleFile({ accept: isPdf, onChange: job.reset });
  const { file } = input;
  const { doc, error, reopen } = useRenderDocument(file);

  const { reset } = job;
  /** Any edit makes an earlier result stale. */
  const dispatch = useCallback(
    (action: Edit) => {
      dispatchEdit(action);
      reset();
    },
    [reset],
  );
  useEffect(() => dispatchEdit({ type: 'reset', count: doc?.pageSizes.length ?? 0 }), [doc]);
  const loaders = useMemo(
    () =>
      doc?.pageSizes.map(
        (_, i) => (signal: AbortSignal) => doc.thumbnail(i, THUMBNAIL_PX, signal),
      ) ?? [],
    [doc],
  );

  // The dragged card's position changes as it moves; read it from a ref so the
  // handlers stay the same object and the cards stay memoised.
  const dragAt = useRef<number | null>(null);
  const [dragging, setDragging] = useState<number | null>(null);
  const drag = useMemo<Drag>(
    () => ({
      start: (at, index) => {
        dragAt.current = at;
        setDragging(index);
      },
      over: (at) => {
        const from = dragAt.current;
        if (from === null || from === at) return;
        dispatch({ type: 'move', from, to: at });
        dragAt.current = at;
      },
      end: () => {
        dragAt.current = null;
        setDragging(null);
      },
    }),
    [dispatch],
  );

  const pages = output(list);
  const removed = list.length - pages.length;
  const turned = pages.filter((p) => p.turns !== 0).length;
  const run = () => {
    if (!file) return;
    job.run(async (call) => organize(await file.arrayBuffer(), pages, call));
  };

  const { state } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF and arrange its pages', 'Save the new PDF']}
      dropping={input.dropping}
      panel={
        <>
          <p>
            {!file
              ? 'Choose a PDF to see its pages.'
              : !doc
                ? 'Opening…'
                : `${pages.length} of ${list.length} page${list.length === 1 ? '' : 's'} kept${
                    removed ? `, ${removed} removed` : ''
                  }${turned ? `, ${turned} turned` : ''}. Drag pages to reorder them.`}
          </p>
          {doc && pages.length === 0 && (
            <Status tone="info">Keep at least one page to save a PDF.</Status>
          )}
          <ActionBar>
            {doc && !unchanged(list) && (
              <Button
                variant="quiet"
                onClick={() => dispatch({ type: 'reset', count: list.length })}
              >
                Undo all changes
              </Button>
            )}
            {state.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Saving…
              </Status>
            )}
            {state.status === 'error' && (
              <ErrorNotice error={state.error} file={input.file} onRetry={run} />
            )}
            {state.status === 'done' && file ? (
              <ResultCard
                name={`${stripExtension(file.name)}-organized.pdf`}
                data={state.result}
                mime="application/pdf"
                ms={state.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={
                  !doc || pages.length === 0 || unchanged(list) || state.status === 'running'
                }
                onClick={run}
              >
                Save PDF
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
      {error && <ErrorNotice error={error} file={file} onRetry={reopen} />}
      {doc && (
        <ol className={styles.grid} aria-label="Pages">
          {list.map((card, at) => {
            const [w, h] = doc.pageSizes[card.index] ?? [1, 1];
            return (
              <PageCard
                key={card.index}
                card={card}
                at={at}
                last={at === list.length - 1}
                aspect={w / h}
                load={loaders[card.index] ?? missing}
                dragging={dragging === card.index}
                drag={drag}
                dispatch={dispatch}
              />
            );
          })}
        </ol>
      )}
    </ToolLayout>
  );
}
