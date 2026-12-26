import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'fill-sign',
  title: 'Fill & Sign PDF',
  summary: 'Fill in forms, and add text, dates, ticks and your signature to any page.',
  category: 'optimize',
  icon: 'sign',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
