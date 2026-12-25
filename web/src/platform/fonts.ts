/**
 * The bundled fonts the engines embed in PDFs (`platform/fonts/*.woff`,
 * cut by `scripts/cut-fonts.py`, and the CJK slices `scripts/cut-cjk.py`
 * cuts, bundled by `vite/cjk-fonts.ts`): downloaded by name when a document
 * needs one, from the same origin. Worker-safe.
 */
import { EngineError } from './errors';

/** Font file URLs by name, e.g. `carlito-bold` → hashed asset URL. */
export const FONT_URLS: Readonly<Record<string, string>> = Object.fromEntries(
  Object.entries(
    import.meta.glob<string>('./fonts/*.woff', { query: '?url', import: 'default', eager: true }),
  ).map(([path, url]) => [path.slice('./fonts/'.length, -'.woff'.length), url]),
);

declare const __CJK_FONTS__: string;

/** The CJK slices' folder (`assets/cjk-<hash>/`), or '' when the build has none. */
const CJK_FOLDER = __CJK_FONTS__;
const CJK_NAME = /^cjk-(regular|bold)-[0-9a-f]+$/;

/** A font's URL, or undefined for one that isn't bundled. */
function fontUrl(name: string): string | undefined {
  if (Object.hasOwn(FONT_URLS, name)) return FONT_URLS[name];
  if (CJK_FOLDER && CJK_NAME.test(name))
    return `${import.meta.env.BASE_URL}${CJK_FOLDER}${name}.woff`;
  return undefined;
}

/** WOFF 1.0's signature, `wOFF`: every bundled font is one. */
const isWoff = (data: Uint8Array) =>
  data[0] === 0x77 && data[1] === 0x4f && data[2] === 0x46 && data[3] === 0x46;

/** A stalled download fails instead of holding the job (and the worker) open. */
const FONT_TIMEOUT_MS = 30_000;

/** Downloads in this worker's lifetime; the HTTP cache keeps them across visits. */
const fonts = new Map<string, Promise<Uint8Array | undefined>>();

/** Whether a font was downloaded, or is downloading, in this worker. */
export const fontRequested = (name: string) => fonts.has(name);

/** A bundled font's bytes. Throws `missing_font` or `font_download`. */
export async function fetchFont(name: string): Promise<Uint8Array> {
  const data = await fetchOptionalFont(name);
  if (!data) throw new EngineError('missing_font', `The font ${name} isn't available.`);
  return data;
}

/**
 * A bundled font's bytes, or undefined when there is no such font: a CJK
 * slice is built only where Noto Sans CJK has characters. Throws `font_download`.
 */
export function fetchOptionalFont(name: string): Promise<Uint8Array | undefined> {
  let pending = fonts.get(name);
  if (!pending) {
    const url = fontUrl(name);
    if (!url) return Promise.resolve(undefined);
    pending = fetch(url, { signal: AbortSignal.timeout(FONT_TIMEOUT_MS) })
      .then(async (response) => {
        if (response.status === 404 && !Object.hasOwn(FONT_URLS, name)) return undefined;
        if (!response.ok) throw new Error(String(response.status));
        const data = new Uint8Array(await response.arrayBuffer());
        // A host that answers a missing file with the page: no such font.
        return isWoff(data) ? data : undefined;
      })
      .catch(() => {
        fonts.delete(name);
        throw new EngineError(
          'font_download',
          "The fonts this needs couldn't be downloaded. Check your connection and try again.",
        );
      });
    fonts.set(name, pending);
  }
  return pending;
}
