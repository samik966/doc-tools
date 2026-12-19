import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'rotate-pdf',
  title: 'Rotate PDF',
  summary: 'Turn all pages, or just the ones you pick, by 90 or 180 degrees.',
  category: 'organize',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
