/** Small, dependency-free helpers for files in the browser. */

const UNITS = ['B', 'KB', 'MB', 'GB'] as const;

/** 1536 → "1.5 KB". */
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${unit === 0 ? value : value.toFixed(value < 10 ? 1 : 0)} ${UNITS[unit]}`;
}

/** "report.final.pdf" → "report.final". */
export function stripExtension(name: string): string {
  const dot = name.lastIndexOf('.');
  return dot > 0 ? name.slice(0, dot) : name;
}

/** Offer bytes to the user as a download. Nothing leaves the device. */
export function saveFile(data: Blob, name: string): void {
  const url = URL.createObjectURL(data);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  a.rel = 'noopener';
  document.body.append(a);
  a.click();
  a.remove();
  // Give the browser a moment to start the download before freeing the memory.
  setTimeout(() => URL.revokeObjectURL(url), 30_000);
}

/**
 * Open the system share sheet for a file. The user picks the app it goes to;
 * dismissing the sheet is not an error.
 */
export async function shareFile(file: File): Promise<void> {
  try {
    await navigator.share({ files: [file] });
  } catch (error) {
    if (!(error instanceof DOMException && error.name === 'AbortError')) throw error;
  }
}

/** Whether a File looks like a PDF (by type or extension). */
export function isPdf(file: File): boolean {
  return file.type === 'application/pdf' || file.name.toLowerCase().endsWith('.pdf');
}

const IMAGE_EXTENSIONS = /\.(jpe?g|png|gif|webp|avif|bmp|tiff?|heic|heif)$/i;

/** Whether a File looks like an image (by type or extension). */
export function isImage(file: File): boolean {
  return file.type.startsWith('image/') || IMAGE_EXTENSIONS.test(file.name);
}

const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

/** File picker `accept` value for Word documents. */
export const DOCX_ACCEPT = `.docx,${DOCX_MIME}`;

/** Whether a File looks like a Word document (.docx, by type or extension). */
export function isDocx(file: File): boolean {
  return file.type === DOCX_MIME || file.name.toLowerCase().endsWith('.docx');
}

/** A check on a whole file's bytes, as a check on the file. */
export const readWith =
  <T>(check: (data: ArrayBuffer) => Promise<T>) =>
  async (file: File): Promise<T> =>
    check(await file.arrayBuffer());

/** A picked file with a stable id, for list keys and reordering. */
export interface FileItem {
  id: string;
  file: File;
}

/** Wrap picked files with stable ids for keys and reordering. */
export function toFileItems(files: File[]): FileItem[] {
  return files.map((file) => ({ id: crypto.randomUUID(), file }));
}
