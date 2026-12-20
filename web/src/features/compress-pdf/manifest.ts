import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'compress-pdf',
  title: 'Compress PDF',
  summary: 'Make a PDF smaller without touching its images, fonts or text quality.',
  category: 'optimize',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
