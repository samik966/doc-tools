/**
 * The bundled fonts the engines embed in PDFs (`platform/fonts/*.woff`,
 * cut by `scripts/cut-fonts.py`): downloaded by name when a document needs
 * one, from the same origin. Worker-safe.
 */
import { EngineError } from './errors';

/** Font file URLs by name, e.g. `carlito-bold` → hashed asset URL. */
export const FONT_URLS: Readonly<Record<string, string>> = Object.fromEntries(
  Object.entries(
    import.meta.glob<string>('./fonts/*.woff', { query: '?url', import: 'default', eager: true }),
  ).map(([path, url]) => [path.slice('./fonts/'.length, -'.woff'.length), url]),
);

/** A stalled download fails instead of holding the job (and the worker) open. */
const FONT_TIMEOUT_MS = 30_000;

/** Downloads in this worker's lifetime; the HTTP cache keeps them across visits. */
const fonts = new Map<string, Promise<Uint8Array>>();

/** Whether a font was downloaded, or is downloading, in this worker. */
export const fontRequested = (name: string) => fonts.has(name);

/** A bundled font's bytes. Throws `missing_font` or `font_download`. */
export function fetchFont(name: string): Promise<Uint8Array> {
  let pending = fonts.get(name);
  if (!pending) {
    const url = FONT_URLS[name];
    if (!url)
      return Promise.reject(new EngineError('missing_font', `The font ${name} isn't available.`));
    pending = fetch(url, { signal: AbortSignal.timeout(FONT_TIMEOUT_MS) })
      .then((response) => {
        if (!response.ok) throw new Error(String(response.status));
        return response.arrayBuffer();
      })
      .then((buffer) => new Uint8Array(buffer))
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
