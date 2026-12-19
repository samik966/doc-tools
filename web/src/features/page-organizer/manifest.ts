import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'page-organizer',
  title: 'Organize Pages',
  summary: 'See every page, then drag to reorder, turn or remove pages, and save a new PDF.',
  category: 'organize',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
