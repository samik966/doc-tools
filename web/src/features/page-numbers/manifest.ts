import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'page-numbers',
  title: 'Add page numbers',
  summary: 'Number pages as real text, in the corner or edge you choose.',
  category: 'optimize',
  icon: 'numbers',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
