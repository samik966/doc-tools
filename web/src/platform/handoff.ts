// Files picked on the home page, waiting for the tool the user chose.
// Module state, not React state: it outlives the route change and is read once.

let pending: File[] = [];

/** Keep files for the next tool that opens. */
export function handOff(files: File[]): void {
  pending = files;
}

/** Take the waiting files, if any. A second call returns none. */
export function takeHandoff(): File[] {
  const files = pending;
  pending = [];
  return files;
}
