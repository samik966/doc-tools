import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'extract-pages',
  title: 'Extract or delete pages',
  summary: 'Keep only the pages you pick, in any order, or remove the ones you don’t need.',
  category: 'organize',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
