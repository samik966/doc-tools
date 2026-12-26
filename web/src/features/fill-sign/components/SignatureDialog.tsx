import { type PointerEvent, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/Button';
import { Choice } from '@/components/Choice';
import { INKS, type Ink } from '../lib/marks';
import styles from './SignatureDialog.module.css';

/** A signature, ready to place: a PNG with a transparent ground, or a picture chosen. */
export interface Signature {
  data: ArrayBuffer;
  /** Width over height. */
  aspect: number;
}

interface Props {
  open: boolean;
  onClose: () => void;
  onDone: (signature: Signature) => void;
}

const MODES = [
  { value: 'draw', label: 'Draw' },
  { value: 'picture', label: 'Use a picture' },
] as const;
const INK_OPTIONS = [
  { value: 'black', label: 'Black' },
  { value: 'blue', label: 'Blue' },
] as const;

/** Space kept around the drawn strokes, in canvas pixels. */
const PAD = 8;

/** A modal to draw a signature with a finger, pen or mouse, or to pick a picture of one. */
export function SignatureDialog({ open, onClose, onDone }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [mode, setMode] = useState<(typeof MODES)[number]['value']>('draw');
  const [ink, setInk] = useState<Ink>('black');
  const [error, setError] = useState<string>();
  // A signature being read: a second press adds nothing.
  const [busy, setBusy] = useState(false);
  const pad = useSignaturePad(ink);

  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (open && !element.open) {
      setError(undefined);
      pad.clear();
      element.showModal();
    }
    if (!open && element.open) element.close();
  }, [open, pad.clear]);

  const finishDrawing = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const signature = await pad.export();
      if (signature) onDone(signature);
    } finally {
      setBusy(false);
    }
  };
  const choosePicture = async (file: File | undefined) => {
    if (!file || busy) return;
    setBusy(true);
    try {
      const bitmap = await createImageBitmap(file);
      const aspect = bitmap.width / bitmap.height;
      onDone({ data: await embeddable(file, bitmap), aspect });
      bitmap.close();
    } catch {
      setError("That picture can't be read. Try a JPEG or PNG.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog
      ref={dialog}
      className={styles.dialog}
      aria-labelledby="signature-title"
      onClose={onClose}
    >
      <h2 id="signature-title" className={styles.title}>
        Your signature
      </h2>
      <Choice
        label="How"
        value={mode}
        options={MODES}
        onChange={(next) => {
          // The pad is drawn anew when it returns: forget the strokes.
          pad.clear();
          setError(undefined);
          setMode(next);
        }}
      />
      {mode === 'draw' ? (
        <>
          <div className={styles.pad}>
            <canvas
              ref={pad.canvas}
              className={styles.canvas}
              aria-label="Signature pad: draw your signature"
              onPointerDown={pad.down}
            />
            <span className={styles.line} aria-hidden="true" />
          </div>
          <div className={styles.row}>
            <Choice label="Ink" value={ink} options={INK_OPTIONS} onChange={setInk} />
            <Button variant="quiet" onClick={pad.clear} disabled={pad.empty}>
              Clear
            </Button>
          </div>
        </>
      ) : (
        <label className={styles.file}>
          <span>A photo or scan of your signature, ideally on white or a clear ground.</span>
          <input
            type="file"
            accept="image/*"
            onChange={(e) => {
              const picked = e.currentTarget.files?.[0];
              // Cleared, so the same file can be chosen again.
              e.currentTarget.value = '';
              choosePicture(picked);
            }}
          />
        </label>
      )}
      {error && (
        <p className={styles.error} role="alert">
          {error}
        </p>
      )}
      <div className={styles.actions}>
        <Button variant="quiet" onClick={onClose}>
          Cancel
        </Button>
        {mode === 'draw' && (
          <Button variant="primary" disabled={pad.empty || busy} onClick={finishDrawing}>
            Use signature
          </Button>
        )}
      </div>
    </dialog>
  );
}

/** Drawing on a canvas with smoothed strokes, and exporting what was drawn, cropped. */
/**
 * The picture's bytes as the PDF engine embeds them: a JPEG or PNG as it is, any other format the
 * browser reads (WebP, GIF, AVIF…) drawn again as a PNG.
 */
async function embeddable(file: File, bitmap: ImageBitmap): Promise<ArrayBuffer> {
  const data = await file.arrayBuffer();
  const head = new Uint8Array(data, 0, Math.min(4, data.byteLength));
  const jpeg = head[0] === 0xff && head[1] === 0xd8 && head[2] === 0xff;
  const png = head[0] === 0x89 && head[1] === 0x50 && head[2] === 0x4e && head[3] === 0x47;
  if (jpeg || png) return data;
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const context = canvas.getContext('2d');
  if (!context) throw new Error('No 2D canvas');
  context.drawImage(bitmap, 0, 0);
  return (await canvas.convertToBlob({ type: 'image/png' })).arrayBuffer();
}

function useSignaturePad(ink: Ink) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const bounds = useRef<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
  const [empty, setEmpty] = useState(true);
  // A stroke under way: other pointers (a palm, a second finger) don't start one.
  const stroking = useRef(false);

  // A new ink recolours what's drawn, so a signature is one colour.
  useEffect(() => {
    const element = canvas.current;
    const context = element?.getContext('2d');
    if (!element || !context || !bounds.current) return;
    context.save();
    context.globalCompositeOperation = 'source-in';
    context.fillStyle = `rgb(${INKS[ink].map((c) => Math.round(c * 255)).join(' ')})`;
    context.fillRect(0, 0, element.width, element.height);
    context.restore();
  }, [ink]);

  const clear = useRef(() => {
    const element = canvas.current;
    element?.getContext('2d')?.clearRect(0, 0, element.width, element.height);
    bounds.current = null;
    stroking.current = false;
    setEmpty(true);
  }).current;

  const down = (e: PointerEvent<HTMLCanvasElement>) => {
    if (stroking.current) return;
    const element = e.currentTarget;
    const ratio = Math.min(globalThis.devicePixelRatio || 1, 3);
    // Size the backing store to the box: on first use, and after the pad was resized (a turned
    // phone), carrying the strokes drawn so far across, scaled.
    const w = Math.round(element.clientWidth * ratio);
    const h = Math.round(element.clientHeight * ratio);
    if (element.width !== w || element.height !== h) {
      const before = bounds.current && document.createElement('canvas');
      const sx = w / element.width;
      const sy = h / element.height;
      if (before) {
        before.width = element.width;
        before.height = element.height;
        before.getContext('2d')?.drawImage(element, 0, 0);
      }
      element.width = w;
      element.height = h;
      const b = bounds.current;
      if (before && b) {
        element.getContext('2d')?.drawImage(before, 0, 0, w, h);
        bounds.current = { x0: b.x0 * sx, y0: b.y0 * sy, x1: b.x1 * sx, y1: b.y1 * sy };
      }
    }
    const context = element.getContext('2d');
    if (!context) return;
    context.lineCap = 'round';
    context.lineJoin = 'round';
    context.strokeStyle = `rgb(${INKS[ink].map((c) => Math.round(c * 255)).join(' ')})`;
    stroking.current = true;
    element.setPointerCapture(e.pointerId);
    const rect = element.getBoundingClientRect();
    const at = (p: {
      clientX: number;
      clientY: number;
      pressure: number;
      pointerType: string;
    }) => ({
      x: (p.clientX - rect.left) * ratio,
      y: (p.clientY - rect.top) * ratio,
      // A pen's pressure thickens the line; a mouse or finger draws evenly.
      width: (p.pointerType === 'pen' ? 1.5 + 2.5 * p.pressure : 2.5) * ratio,
    });
    const grow = (x: number, y: number) => {
      const b = bounds.current;
      bounds.current = b
        ? {
            x0: Math.min(b.x0, x),
            y0: Math.min(b.y0, y),
            x1: Math.max(b.x1, x),
            y1: Math.max(b.y1, y),
          }
        : { x0: x, y0: y, x1: x, y1: y };
    };
    let last = at(e);
    let mid = { x: last.x, y: last.y };
    // A dot for a tap.
    context.beginPath();
    context.fillStyle = context.strokeStyle;
    context.arc(last.x, last.y, last.width / 2, 0, Math.PI * 2);
    context.fill();
    grow(last.x, last.y);
    setEmpty(false);
    const move = (m: globalThis.PointerEvent) => {
      // Only the pointer that began the stroke draws it: not a resting palm or second finger.
      if (m.pointerId !== e.pointerId) return;
      for (const p of m.getCoalescedEvents?.() ?? [m]) {
        const next = at(p);
        const nextMid = { x: (last.x + next.x) / 2, y: (last.y + next.y) / 2 };
        context.beginPath();
        context.lineWidth = next.width;
        context.moveTo(mid.x, mid.y);
        context.quadraticCurveTo(last.x, last.y, nextMid.x, nextMid.y);
        context.stroke();
        grow(next.x, next.y);
        last = next;
        mid = nextMid;
      }
    };
    const up = (u: globalThis.PointerEvent) => {
      if (u.pointerId !== e.pointerId) return;
      stroking.current = false;
      element.removeEventListener('pointermove', move);
      element.removeEventListener('pointerup', up);
      element.removeEventListener('pointercancel', up);
      element.removeEventListener('lostpointercapture', up);
    };
    element.addEventListener('pointermove', move);
    element.addEventListener('pointerup', up);
    element.addEventListener('pointercancel', up);
    // Also when the pad goes away mid-stroke (the mode changed): the stroke ends either way.
    element.addEventListener('lostpointercapture', up);
  };

  /** The strokes, cropped to what was drawn, as a PNG. */
  const exportPng = async (): Promise<Signature | undefined> => {
    const element = canvas.current;
    const b = bounds.current;
    if (!element || !b) return undefined;
    const x = Math.max(Math.floor(b.x0) - PAD, 0);
    const y = Math.max(Math.floor(b.y0) - PAD, 0);
    const w = Math.min(Math.ceil(b.x1) + PAD, element.width) - x;
    const h = Math.min(Math.ceil(b.y1) + PAD, element.height) - y;
    const crop = document.createElement('canvas');
    crop.width = w;
    crop.height = h;
    crop.getContext('2d')?.drawImage(element, x, y, w, h, 0, 0, w, h);
    const blob = await new Promise<Blob | null>((resolve) => crop.toBlob(resolve, 'image/png'));
    return blob ? { data: await blob.arrayBuffer(), aspect: w / h } : undefined;
  };

  return { canvas, empty, clear, down, export: exportPng };
}
