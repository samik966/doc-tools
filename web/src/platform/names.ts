import { stripExtension } from './files';

/**
 * Output file names: each input's name with the new extension, one for all
 * or one per input. Names that would collide (photo.png and photo.jpg to
 * WebP) get -2, -3, … in input order.
 */
export function outputNames(inputs: string[], ext: string | readonly string[]): string[] {
  const taken = new Set<string>();
  return inputs.map((input, i) => {
    const base = stripExtension(input);
    const extension = typeof ext === 'string' ? ext : (ext[i] ?? 'bin');
    let name = `${base}.${extension}`;
    for (let n = 2; taken.has(name.toLowerCase()); n++) name = `${base}-${n}.${extension}`;
    taken.add(name.toLowerCase());
    return name;
  });
}
