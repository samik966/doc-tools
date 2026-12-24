import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'compress-pdf',
  title: 'Compress PDF',
  summary: 'Make a PDF smaller, mostly by shrinking its pictures.',
  category: 'optimize',
  icon: 'compress',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
