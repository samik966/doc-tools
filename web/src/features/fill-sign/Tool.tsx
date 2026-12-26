import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { ErrorNotice } from '@/components/ErrorNotice';
import { FileList } from '@/components/FileList';
import { FilePicker } from '@/components/FilePicker';
import { Icon, type IconName } from '@/components/Icon';
import { ResultCard } from '@/components/ResultCard';
import { Status } from '@/components/Status';
import { ToolLayout } from '@/components/ToolLayout';
import {
  type FillOptions,
  type FormField,
  fillForm,
  fillLines,
  fillPieces,
  formFields,
  markLines,
  needsShaping,
  placeMarks,
} from '@/engines/pdf/client';
import { openDocument } from '@/engines/render/client';
import { shape } from '@/engines/shape/client';
import { useFocusedItem } from '@/hooks/useFocusedItem';
import { useJob } from '@/hooks/useJob';
import { useNearRows } from '@/hooks/useNearRows';
import { useOpenDocument } from '@/hooks/useOpenDocument';
import { useSingleFile } from '@/hooks/useSingleFile';
import { isPdf, readWith, stripExtension } from '@/platform/files';
import type { CallOptions } from '@/platform/worker-rpc';
import { FieldBox } from './components/FieldBox';
import { MarkView } from './components/MarkView';
import { PageView } from './components/PageView';
import { type Signature, SignatureDialog } from './components/SignatureDialog';
import { useColumn } from './hooks/useColumn';
import { changedValues, fillable, initialValues, shown, signedFields } from './lib/fields';
import {
  clampBox,
  covered,
  freeSpot,
  marksReducer,
  type NewMark,
  NO_MARKS,
  placeable,
  today,
  toSpecs,
} from './lib/marks';
import styles from './Tool.module.css';

type Tool = 'text' | 'date' | 'check' | 'cross' | 'signature';
const TOOLS: { id: Tool; label: string; icon: IconName }[] = [
  { id: 'text', label: 'Text', icon: 'text' },
  { id: 'date', label: 'Date', icon: 'date' },
  { id: 'check', label: 'Tick', icon: 'tick' },
  { id: 'cross', label: 'Cross', icon: 'close' },
  { id: 'signature', label: 'Signature', icon: 'pen' },
];

const missing = () => Promise.reject(new Error('No such page.'));

/** Sizes of new marks, in points. */
const TEXT_SIZE = 12;
const CHECK_SIDE = 14;
const SIGNATURE_WIDTH = 150;

/** Where a box is placed in a widget: `[x, y, w, h]` in points. */
type Box = [number, number, number, number];

/**
 * Fill `data`'s form (transferred): answers in scripts that need shaping are measured and shaped
 * by the shape engine first (ADR 0031). With `lock`, the `stored` answers count too, as locking
 * may draw them anew. The file goes to the PDF worker and back, never copied.
 */
async function fillAnswers(
  data: ArrayBuffer,
  fill: FillOptions,
  stored: string[],
  call: CallOptions,
): Promise<Uint8Array> {
  const answers = [...Object.values(fill.values), ...(fill.lock ? stored : [])];
  if (!(await needsShaping(answers.join('\n')))) return fillForm(data, fill, call);
  const pieces = await fillPieces(data, fill, call);
  if (pieces.result.length === 0) return fillForm(buffer(pieces.file), fill, call);
  const measured = await shape(pieces.result, false, call);
  const lines = await fillLines(buffer(pieces.file), fill, measured.lines, call);
  const shaped = lines.result.length > 0 ? await shape(lines.result, false, call) : undefined;
  const answered = {
    ...fill,
    shaped: { pieces: measured.lines, ...(shaped && { lines: shaped }) },
  };
  return fillForm(buffer(lines.file), answered, call);
}

/** Pages rendered beyond the viewport, above and below: pictures load 600 px ahead. */
const MARGIN = 1600;

/** The page most in view inside `root`, and the middle of its part in view, in page points. */
function inView(root: HTMLElement, sizes: [number, number][]) {
  // Below the sticky bar of tools: the part of the window the pages show in.
  const edge = root.querySelector('[role="toolbar"]')?.getBoundingClientRect().bottom ?? 0;
  let best = { page: 0, x: 0, y: 0, seen: Number.NEGATIVE_INFINITY };
  for (const sheet of root.querySelectorAll<HTMLElement>('[data-page]')) {
    const r = sheet.getBoundingClientRect();
    const top = Math.max(r.top, edge);
    const bottom = Math.min(r.bottom, innerHeight);
    // How much shows; when none does, how far it is (negative), so the nearest page wins.
    const seen = bottom - top;
    if (seen <= best.seen) continue;
    const page = Number(sheet.dataset.page);
    const scale = (sizes[page]?.[0] ?? 0) / r.width;
    // The middle of the part that shows, or of the page when none does.
    const middle = seen > 0 ? (top + bottom) / 2 - r.top : r.height / 2;
    best = { page, x: (r.width / 2) * scale, y: middle * scale, seen };
  }
  return best;
}

export default function FillSign() {
  const job = useJob<Uint8Array>();
  const [state, dispatch] = useReducer(marksReducer, NO_MARKS);
  const [values, setValues] = useState<Record<string, string>>({});
  const [lock, setLock] = useState(false);
  /** Signatures made, by id: their bytes for the engine, and a URL to show them. */
  const [signatures, setSignatures] = useState<(Signature & { id: number; url: string })[]>([]);
  const signature = signatures.at(-1);
  const pictures = useMemo(() => new Map(signatures.map((s) => [s.id, s.data])), [signatures]);
  /** Where the signature being made goes: a signature field's box, or the page in view. */
  const [signing, setSigning] = useState<{ page: number; box?: Box } | null>(null);
  const viewer = useRef<HTMLDivElement>(null);

  const input = useSingleFile({
    accept: isPdf,
    inspect: readWith(formFields),
    onChange: (next) => {
      job.reset();
      // A retry checks the same file again: the work on it stays.
      if (next !== undefined && next === input.file) return;
      dispatch({ type: 'clear' });
      setLock(false);
    },
  });
  const { file } = input;
  const fields = useMemo<FormField[]>(
    () => (input.info.status === 'done' ? input.info.result : []),
    [input.info],
  );
  useEffect(() => setValues(initialValues(fields)), [fields]);
  const { doc, error: openError, reopen } = useOpenDocument(file, openDocument);
  const sizes = doc?.pageSizes ?? [];
  // One function per page, kept while the document is open, so pages don't render again.
  const renders = useMemo(
    () =>
      doc?.pageSizes.map(
        (_, i) => (width: number, signal: AbortSignal) => doc.thumbnail(i, width, signal),
      ) ?? [],
    [doc],
  );

  // Only the pages near the viewport are rendered, each at its offset in the
  // column: 5100 pages lay out as a few. Pages with form fields or marks, and
  // the focused one, stay rendered, so Tab reaches every field.
  const column = useRef<HTMLDivElement>(null);
  const { width, gap } = useColumn(column, doc !== undefined);
  const ends = useMemo(() => {
    if (!width || !doc) return [];
    let bottom = 0;
    return doc.pageSizes.map(([w, h]) => {
      // A page without a size (a damaged PDF) counts as square.
      bottom += width * (w > 0 && h > 0 ? h / w : 1) + gap;
      return bottom;
    });
  }, [doc, width, gap]);
  const near = useNearRows(column, ends, MARGIN);
  const focused = useFocusedItem(column);
  const fieldPages = useMemo(
    () => new Set(fields.flatMap((field) => field.widgets.map((w) => w.page))),
    [fields],
  );

  const markPages = new Set(state.marks.map((m) => m.page));

  const { reset } = job;
  /** Any edit makes an earlier result stale. */
  const act = useCallback(
    (action: Parameters<typeof dispatch>[0]) => {
      dispatch(action);
      reset();
    },
    [reset],
  );
  const setValue = (name: string, value: string) => {
    setValues((v) => ({ ...v, [name]: value }));
    reset();
  };

  // Free the signatures' URLs when the tool closes.
  const urls = useRef<string[]>([]);
  useEffect(
    () => () => {
      for (const url of urls.current) URL.revokeObjectURL(url);
    },
    [],
  );

  /** Add a mark, moved off the marks it would cover unless it was fitted to a place on purpose. */
  const add = (mark: NewMark, fitted = false) =>
    act({
      type: 'add',
      mark: fitted ? mark : freeSpot(mark, state.marks, sizes[mark.page] ?? [0, 0]),
    });

  const place = (tool: Tool) => {
    if (!viewer.current || sizes.length === 0) return;
    const at = inView(viewer.current, sizes);
    if (tool === 'signature') {
      if (signature) placeSignature(signature, at.page, at);
      else setSigning({ page: at.page });
      return;
    }
    const size = sizes[at.page] ?? [0, 0];
    const base = { page: at.page, ink: 'black' as const };
    let mark: NewMark;
    if (tool === 'check' || tool === 'cross') {
      const { x, y } = clampBox(
        at.x - CHECK_SIDE / 2,
        at.y - CHECK_SIDE / 2,
        CHECK_SIDE,
        CHECK_SIDE,
        size,
      );
      mark = { ...base, kind: tool, x, y, w: CHECK_SIDE, h: CHECK_SIDE };
    } else {
      const text = tool === 'date' ? today() : '';
      const { x, y } = clampBox(at.x - 40, at.y - TEXT_SIZE / 2, 80, TEXT_SIZE * 1.15, size);
      mark = { ...base, kind: 'text', text, size: TEXT_SIZE, x, y, w: 0, h: 0 };
    }
    add(mark);
  };

  /** Place `s` centred on `at`, or fitted into a signature field's box. */
  const placeSignature = (
    s: Signature & { id: number },
    page: number,
    at: { x: number; y: number },
    box?: Box,
  ) => {
    const size = sizes[page] ?? [0, 0];
    // As wide as a signature usually is, smaller if that won't fit the page.
    let w = Math.min(SIGNATURE_WIDTH, size[0], size[1] * s.aspect);
    let h = w / s.aspect;
    let x = at.x - w / 2;
    let y = at.y - h / 2;
    if (box) {
      const [bx, by, bw, bh] = box;
      const scale = Math.min(bw / s.aspect, bh) / h;
      w *= scale;
      h *= scale;
      x = bx + (bw - w) / 2;
      y = by + (bh - h) / 2;
    }
    add(
      {
        kind: 'picture',
        picture: s.id,
        page,
        ink: 'black',
        ...clampBox(x, y, w, h, size),
        w,
        h,
      },
      box !== undefined,
    );
  };

  const signed = (s: Signature) => {
    // One id per signature made, counted where each is kept, so no two share one.
    const id = urls.current.length + 1;
    const next = { ...s, id, url: URL.createObjectURL(new Blob([s.data])) };
    urls.current.push(next.url);
    setSignatures((list) => [...list, next]);
    const target = signing;
    setSigning(null);
    if (!target || !viewer.current) return;
    if (target.box) placeSignature(next, target.page, { x: 0, y: 0 }, target.box);
    else {
      // The page in view now: the pages may have scrolled behind the dialog.
      const at = inView(viewer.current, sizes);
      placeSignature(next, at.page, at);
    }
  };

  const changed = changedValues(fields, values);
  const editable = fields.filter((f) => fillable(f) && f.widgets.some(shown)).length;
  const ready =
    doc !== undefined && (state.marks.some(placeable) || Object.keys(changed).length > 0 || lock);

  const run = () => {
    if (!file || !ready) return;
    const fill = { values: changed, lock };
    const marks = toSpecs(state.marks, pictures);
    job.run(async (call) => {
      let data = await file.arrayBuffer();
      if (Object.keys(fill.values).length > 0 || fill.lock) {
        const stored = fields.map((f) => f.value);
        data = buffer(await fillAnswers(data, fill, stored, call));
      }
      if (marks.length === 0) return new Uint8Array(data);
      // Text in scripts that need shaping goes through the shape engine first (ADR 0021).
      const texts = marks.flatMap((m) => (m.kind === 'text' ? [m.text] : []));
      const shaped =
        texts.length > 0 && (await needsShaping(texts.join('\n')))
          ? await shape(await markLines(texts), false, call)
          : undefined;
      return placeMarks(data, { marks, ...(shaped && { shaped }) }, call);
    });
  };

  const pagesWithMarks = markPages.size;
  const { state: jobState } = job;
  return (
    <ToolLayout
      steps={['Choose a PDF', 'Fill it in and sign']}
      dropping={input.dropping}
      panel={
        <>
          <p>
            {!doc
              ? file
                ? 'Opening…'
                : 'Choose a PDF to fill in or sign.'
              : state.marks.length === 0
                ? 'Add text, a date, a tick or your signature with the buttons above the pages, then drag it into place.'
                : `${state.marks.length} mark${state.marks.length === 1 ? '' : 's'} on ${pagesWithMarks} page${pagesWithMarks === 1 ? '' : 's'}.`}
          </p>
          {editable > 0 && (
            <>
              <p>
                This PDF has a form with {editable} field{editable === 1 ? '' : 's'}: type in its
                boxes on the pages.
              </p>
              <Checkbox
                label="Lock the answers so they can't be changed"
                checked={lock}
                onChange={(on) => {
                  setLock(on);
                  reset();
                }}
              />
            </>
          )}
          {signedFields(fields) > 0 && (
            <Status tone="info">
              This PDF is signed digitally. Saving it breaks that signature.
            </Status>
          )}
          <ActionBar>
            {input.info.status === 'error' && (
              <ErrorNotice error={input.info.error} file={file} onRetry={input.recheck} />
            )}
            {openError && <ErrorNotice error={openError} file={file} onRetry={reopen} />}
            {jobState.status === 'running' && (
              <Status tone="working" onCancel={job.cancel}>
                Saving…
              </Status>
            )}
            {jobState.status === 'error' && (
              <ErrorNotice error={jobState.error} file={file} onRetry={run} />
            )}
            {jobState.status === 'done' && file ? (
              <ResultCard
                name={`${stripExtension(file.name)}-signed.pdf`}
                data={jobState.result}
                mime="application/pdf"
                ms={jobState.ms}
              />
            ) : (
              <Button
                variant="primary"
                disabled={!ready || jobState.status === 'running'}
                onClick={run}
              >
                Save PDF
              </Button>
            )}
          </ActionBar>
        </>
      }
    >
      {!file && (
        <FilePicker accept=".pdf,application/pdf" label="Choose a PDF" onFiles={input.choose} />
      )}
      {input.rejected && <Status tone="info">That file isn't a PDF.</Status>}
      {input.tooLarge && <Status tone="error">{input.tooLarge}</Status>}
      <FileList items={input.items} onChange={input.clear} />
      {doc && (
        <div ref={viewer} className={styles.viewer} data-viewer>
          <div className={styles.toolbar} role="toolbar" aria-label="Add to the page">
            {TOOLS.map((t) => (
              <button
                key={t.id}
                type="button"
                className={styles.tool}
                aria-label={t.label}
                title={t.label}
                onClick={() => place(t.id)}
              >
                <Icon name={t.icon} />
                <span className={styles.label}>{t.label}</span>
              </button>
            ))}
            {signature && (
              <button
                type="button"
                className={styles.tool}
                aria-label="New signature"
                title="New signature"
                onClick={() =>
                  viewer.current && setSigning({ page: inView(viewer.current, sizes).page })
                }
              >
                <Icon name="newPen" />
                <span className={styles.label}>New signature</span>
              </button>
            )}
          </div>
          <div
            ref={column}
            className={styles.pages}
            style={{ height: Math.max(0, (ends.at(-1) ?? 0) - gap) }}
          >
            {sizes.map((size, page) => {
              const held =
                (page >= near.first && page <= near.last) ||
                page === focused ||
                fieldPages.has(page) ||
                markPages.has(page);
              if (!held || !width) return null;
              return (
                <PageView
                  // biome-ignore lint/suspicious/noArrayIndexKey: pages are fixed for a document.
                  key={page}
                  index={page}
                  top={ends[page - 1] ?? 0}
                  size={size}
                  render={renders[page] ?? missing}
                  // Selecting changes nothing saved, so it keeps any result.
                  onBackground={() => dispatch({ type: 'select', id: null })}
                >
                  {fields.flatMap((field) =>
                    field.widgets
                      .filter(
                        (w) =>
                          w.page === page &&
                          shown(w) &&
                          // A signed field shows the signature alone, as the saved page will.
                          !(field.kind === 'signature' && covered(w.box, page, state.marks)),
                      )
                      .map((widget, i) => (
                        <FieldBox
                          // biome-ignore lint/suspicious/noArrayIndexKey: a field's widgets are fixed.
                          key={`${field.name}/${i}`}
                          field={field}
                          widget={widget}
                          value={values[field.name] ?? ''}
                          onChange={(v) => setValue(field.name, v)}
                          onSign={(w) => {
                            if (signature) placeSignature(signature, page, { x: 0, y: 0 }, w.box);
                            else setSigning({ page, box: w.box });
                          }}
                        />
                      )),
                  )}
                  {state.marks
                    .filter((m) => m.page === page)
                    .map((mark) => (
                      <MarkView
                        key={mark.id}
                        mark={mark}
                        page={size}
                        selected={state.selected === mark.id}
                        picture={
                          mark.kind === 'picture'
                            ? signatures.find((s) => s.id === mark.picture)?.url
                            : undefined
                        }
                        dispatch={act}
                        onSelect={(id) => dispatch({ type: 'select', id })}
                      />
                    ))}
                </PageView>
              );
            })}
          </div>
        </div>
      )}
      <SignatureDialog open={signing !== null} onClose={() => setSigning(null)} onDone={signed} />
    </ToolLayout>
  );
}

/** The bytes of `data` as a buffer of their own, for the next engine call. */
function buffer(data: Uint8Array): ArrayBuffer {
  return data.byteOffset === 0 && data.byteLength === data.buffer.byteLength
    ? (data.buffer as ArrayBuffer)
    : (data.slice().buffer as ArrayBuffer);
}
