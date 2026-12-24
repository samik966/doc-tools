import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'watermark-pdf',
  title: 'Watermark PDF',
  summary: 'Stamp text such as DRAFT or CONFIDENTIAL across every page.',
  category: 'optimize',
  icon: 'stamp',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
