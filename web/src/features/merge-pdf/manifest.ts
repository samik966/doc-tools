import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'merge-pdf',
  title: 'Merge PDF',
  summary: 'Combine several PDFs into one file, in the order you choose.',
  category: 'organize',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
