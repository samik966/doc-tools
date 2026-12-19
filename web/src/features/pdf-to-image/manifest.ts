import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'pdf-to-image',
  title: 'PDF to Image',
  summary: 'Save PDF pages as PNG, JPEG or WebP images, at screen or print resolution.',
  category: 'convert',
  from: 'PDF',
  to: 'PNG · JPEG · WebP',
  load: () => import('./Tool'),
};
