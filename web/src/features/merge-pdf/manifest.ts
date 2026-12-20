import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'merge-pdf',
  title: 'Merge PDF',
  summary: 'Combine several PDFs into one file, in the order you choose.',
  category: 'organize',
  load: () => import('./Tool'),
};
