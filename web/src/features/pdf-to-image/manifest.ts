import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'pdf-to-image',
  title: 'PDF to Image',
  summary: 'Save PDF pages as PNG, JPEG or WebP images, at screen or print resolution.',
  category: 'convert',
  icon: 'pageToPicture',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
