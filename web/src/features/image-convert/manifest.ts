import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'image-convert',
  title: 'Convert Images',
  summary: 'Convert images to PNG, JPEG or WebP. Location and camera data are removed.',
  category: 'convert',
  from: 'Images',
  to: 'PNG · JPEG · WebP',
  load: () => import('./Tool'),
};
