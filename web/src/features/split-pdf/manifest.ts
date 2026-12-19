import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'split-pdf',
  title: 'Split PDF',
  summary: 'Break a PDF into several files: every few pages, or by page ranges.',
  category: 'organize',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
