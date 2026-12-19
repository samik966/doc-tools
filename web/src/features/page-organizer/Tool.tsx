import { useEffect, useMemo, useState } from 'react';
import { organize } from '@/engines/pdf/client';
import { openDocument, type RenderDocument } from '@/engines/render/client';
import { EngineError } from '@/platform/errors';
import { isPdf, stripExtension } from '@/platform/files';
import {
  Button,
  type FileItem,
  FileList,
  FilePicker,
  ResultCard,
  Status,
  Thumbnail,
  ToolLayout,
  toFileItems,
  useJob,
} from '@/ui';
import { type Card, cards, move, output, toggleRemoved, turn, unchanged } from './pages';
import styles from './Tool.module.css';

/** Thumbnail width in pixels: the card's CSS width at up to 2× density. */
const THUMBNAIL_PX = Math.round(160 * Math.min(globalThis.devicePixelRatio || 1, 2));

/** Opens `file` in the render engine while it is chosen; closes it after. */
function useRenderDocument(file: File | undefined) {
  const [doc, setDoc] = useState<RenderDocument>();
  const [error, setError] = useState<EngineError>();
  useEffect(() => {
    setDoc(undefined);
    setError(undefined);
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
  }, [file]);
  return { doc, error };
}

export default function PageOrganizer() {
  const [items, setItems] = useState<FileItem[]>([]);
  const [rejected, setRejected] = useState(false);
  const [list, setList] = useState<Card[]>([]);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const job = useJob<Uint8Array>();
  const file = items[0]?.file;
  const { doc, error } = useRenderDocument(file);

  useEffect(() => setList(doc ? cards(doc.pageSizes.length) : []), [doc]);
  const loaders = useMemo(
    () => doc?.pageSizes.map((_, i) => () => doc.thumbnail(i, THUMBNAIL_PX)) ?? [],
    [doc],
  );

  const edit = (next: Card[]) => {
    setList(next);
    job.reset();
  };
  const choose = (files: File[]) => {
    const picked = files[0];
    if (!picked) return;
    setRejected(!isPdf(picked));
    if (!isPdf(picked)) return;
    setItems(toFileItems([picked]));
    job.reset();
  };

  const pages = output(list);
  const removed = list.length - pages.length;
  const turned = pages.filter((p) => p.turns !== 0).length;
  const run = () => {
    if (!file) return;
    job.run(async () => organize(await file.arrayBuffer(), pages));
  };

  const { state } = job;
  return (
    <ToolLayout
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
          <Button
            variant="primary"
            disabled={!doc || pages.length === 0 || unchanged(list) || state.status === 'running'}
            onClick={run}
          >
            Save PDF
          </Button>
          {doc && !unchanged(list) && (
            <Button variant="quiet" onClick={() => edit(cards(list.length))}>
              Undo all changes
            </Button>
          )}
          {state.status === 'running' && <Status tone="working">Saving…</Status>}
          {state.status === 'error' && <Status tone="error">{state.error.message}</Status>}
          {state.status === 'done' && file && (
            <ResultCard
              name={`${stripExtension(file.name)}-organized.pdf`}
              data={state.result}
              mime="application/pdf"
              ms={state.ms}
            />
          )}
        </>
      }
    >
      <FilePicker
        accept=".pdf,application/pdf"
        label="Choose a PDF"
        hint="or drop it here · it stays on this device"
        onFiles={choose}
      />
      {rejected && <Status tone="info">That file isn't a PDF.</Status>}
      <FileList
        items={items}
        onChange={(next) => {
          setItems(next);
          job.reset();
        }}
      />
      {error && <Status tone="error">{error.message}</Status>}
      {doc && (
        <ol className={styles.grid} aria-label="Pages">
          {list.map((card, at) => {
            const n = card.index + 1;
            const [w, h] = doc.pageSizes[card.index] ?? [1, 1];
            return (
              <li
                key={card.index}
                className={styles.card}
                data-removed={card.removed || undefined}
                data-dragging={dragIndex === at || undefined}
                aria-label={`Page ${n}${card.removed ? ', removed' : ''}`}
                draggable
                onDragStart={(e) => {
                  e.dataTransfer.effectAllowed = 'move';
                  e.dataTransfer.setData('text/plain', String(n));
                  setDragIndex(at);
                }}
                onDragEnd={() => setDragIndex(null)}
                onDragOver={(e) => {
                  if (dragIndex === null) return;
                  e.preventDefault();
                  if (dragIndex === at) return;
                  edit(move(list, dragIndex, at));
                  setDragIndex(at);
                }}
              >
                <Thumbnail
                  load={loaders[card.index] ?? (() => Promise.reject())}
                  aspect={w / h}
                  turns={card.turns}
                  label={`Page ${n}`}
                />
                <span className={styles.number}>
                  {card.removed ? `Page ${n} · removed` : `Page ${n}`}
                </span>
                <div className={styles.actions}>
                  <Button
                    variant="quiet"
                    aria-label={`Move page ${n} earlier`}
                    disabled={at === 0}
                    onClick={() => edit(move(list, at, at - 1))}
                  >
                    ←
                  </Button>
                  <Button
                    variant="quiet"
                    aria-label={`Turn page ${n} left`}
                    onClick={() => edit(turn(list, at, -1))}
                  >
                    ↺
                  </Button>
                  <Button
                    variant="quiet"
                    aria-label={`Turn page ${n} right`}
                    onClick={() => edit(turn(list, at, 1))}
                  >
                    ↻
                  </Button>
                  <Button
                    variant="quiet"
                    aria-label={`${card.removed ? 'Restore' : 'Remove'} page ${n}`}
                    onClick={() => edit(toggleRemoved(list, at))}
                  >
                    {card.removed ? '↩' : '✕'}
                  </Button>
                  <Button
                    variant="quiet"
                    aria-label={`Move page ${n} later`}
                    disabled={at === list.length - 1}
                    onClick={() => edit(move(list, at, at + 1))}
                  >
                    →
                  </Button>
                </div>
              </li>
            );
          })}
        </ol>
      )}
    </ToolLayout>
  );
}
