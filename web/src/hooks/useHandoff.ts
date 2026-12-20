import { useEffect } from 'react';
import { takeHandoff } from '@/platform/handoff';

/** On mount, pass files handed over from the home page to `onFiles`. */
export function useHandoff(onFiles: (files: File[]) => void): void {
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once on mount; the handoff is read a single time.
  useEffect(() => {
    const files = takeHandoff();
    if (files.length > 0) onFiles(files);
  }, []);
}
