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
import { openDocument } from '@/engines/render/client';
import { useFocusedItem } from '@/hooks/useFocusedItem';
import { useJob } from '@/hooks/useJob';
import { useNearRows } from '@/hooks/useNearRows';
import { useOpenDocument } from '@/hooks/useOpenDocument';
import { useSingleFile } from '@/hooks/useSingleFile';
import { EngineError } from '@/platform/errors';
import { isPdf, stripExtension } from '@/platform/files';
import { type Drag, PageCard } from './components/PageCard';
import { useGrid } from './hooks/useGrid';
import { type Edit, edit, output, unchanged } from './lib/pages';
import styles from './Tool.module.css';

/** Thumbnail width in pixels: the card's CSS width at up to 2× density. */
const THUMBNAIL_PX = Math.round(160 * Math.min(globalThis.devicePixelRatio || 1, 2));

/** Cards rendered beyond the viewport, above and below: thumbnails load 400 px ahead. */
const MARGIN = 1200;

const missing = () => Promise.reject(new EngineError('bad_request', 'No such page.'));

export default function PageOrganizer() {
  const [list, dispatchEdit] = useReducer(edit, []);
  const job = useJob<Uint8Array>();
  const input = useSingleFile({ accept: isPdf, onChange: job.reset });
  const { file } = input;
  const { doc, error, reopen } = useOpenDocument(file, openDocument);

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

  // Only the rows near the viewport are rendered, each card placed at its
  // row's and column's offset: 5100 pages lay out as a few dozen. The dragged card and
  // the focused one stay rendered wherever they are.
  const grid = useRef<HTMLOListElement>(null);
  const { columns, column, row, gap } = useGrid(grid, doc !== undefined && list.length > 0);
  const rows = Math.ceil(list.length / columns);
  const ends = useMemo(
    // None until a card is measured: rows of no height would all be near.
    () => (row ? Array.from({ length: rows }, (_, i) => (i + 1) * (row + gap)) : []),
    [rows, row, gap],
  );
  const near = useNearRows(grid, ends, MARGIN);
  const focused = useFocusedItem(grid);
  const held = new Set([dragging, focused].filter((index) => index !== null));
  // Before the first card is measured: the first rows, to measure.
  const shownFrom = row ? near.first * columns : 0;
  const shownTo = row ? (near.last + 1) * columns : columns * 4;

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
      steps={['Choose a PDF and arrange its pages']}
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
        <ol
          ref={grid}
          className={styles.grid}
          aria-label="Pages"
          style={{ height: row ? rows * (row + gap) - gap : undefined }}
        >
          {list.map((card, at) => {
            if ((at < shownFrom || at >= shownTo) && !held.has(card.index)) return null;
            const [w, h] = doc.pageSizes[card.index] ?? [1, 1];
            return (
              <PageCard
                key={card.index}
                count={list.length}
                top={Math.floor(at / columns) * (row + gap)}
                left={(at % columns) * (column + gap)}
                width={column}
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
