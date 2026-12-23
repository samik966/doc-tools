import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'compress-pdf',
  title: 'Compress PDF',
  summary: 'Make a PDF smaller: losslessly, or by re-compressing its pictures.',
  category: 'optimize',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
