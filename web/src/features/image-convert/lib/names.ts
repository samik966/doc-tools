import { stripExtension } from '@/platform/files';

/**
 * Output file names: each input's name with the new extension. Names that
 * would collide (photo.png and photo.jpg to WebP) get -2, -3, … in input order.
 */
export function outputNames(inputs: string[], ext: string): string[] {
  const taken = new Set<string>();
  return inputs.map((input) => {
    const base = stripExtension(input);
    let name = `${base}.${ext}`;
    for (let n = 2; taken.has(name.toLowerCase()); n++) name = `${base}-${n}.${ext}`;
    taken.add(name.toLowerCase());
    return name;
  });
}
