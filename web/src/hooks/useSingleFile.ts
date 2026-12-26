import { useState } from 'react';
import { useHandoff } from '@/hooks/useHandoff';
import { type JobState, useJob } from '@/hooks/useJob';
import { useWindowDrop } from '@/hooks/useWindowDrop';
import { type FileItem, toFileItems } from '@/platform/files';
import { tooLarge as sizeProblem } from '@/platform/limits';

interface Options<T> {
  /** Whether a picked file is the right kind. */
  accept: (file: File) => boolean;
  /** Read what the tool needs to know about the file, e.g. its page count. Given the file, so a check can read just its start. */
  inspect?: (file: File) => Promise<T>;
  /**
   * Called whenever the file changes, e.g. to clear a stale result: with the file chosen (the same
   * one again on a retry), or nothing when it was removed.
   */
  onChange?: (file: File | undefined) => void;
}

/** One input file for a tool: picking, dropping anywhere on the page, or taking a file from the home page, rejecting, removing, and inspecting it. */
export function useSingleFile<T>({ accept, inspect, onChange }: Options<T>) {
  const [items, setItems] = useState<FileItem[]>([]);
  const [rejected, setRejected] = useState(false);
  const [tooLarge, setTooLarge] = useState<string>();
  const info = useJob<T>();

  const choose = (files: File[]) => {
    const picked = files[0];
    if (!picked) return;
    const ok = accept(picked);
    setRejected(!ok);
    const problem = ok ? sizeProblem([picked]) : undefined;
    setTooLarge(problem);
    if (!ok || problem) return;
    setItems(toFileItems([picked]));
    onChange?.(picked);
    if (inspect) info.run(() => inspect(picked));
    else info.reset();
  };
  useHandoff(choose);
  const dropping = useWindowDrop(choose);
  const clear = (next: FileItem[]) => {
    setItems(next);
    info.reset();
    onChange?.(next[0]?.file);
  };

  /** Picks the same file again after a failed check: checks it anew and clears any stale result. */
  const recheck = () => {
    const file = items[0]?.file;
    if (file) choose([file]);
  };

  const state: JobState<T> = info.state;
  return {
    items,
    file: items[0]?.file,
    rejected,
    tooLarge,
    info: state,
    choose,
    recheck,
    clear,
    dropping,
  };
}
