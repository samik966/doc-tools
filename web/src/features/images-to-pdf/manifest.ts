import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'images-to-pdf',
  title: 'Images to PDF',
  summary: 'Turn photos and scans into one PDF, a page per image, without losing quality.',
  category: 'convert',
  from: 'JPG, PNG, …',
  to: 'PDF',
  load: () => import('./Tool'),
};
