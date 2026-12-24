import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'image-convert',
  title: 'Convert Images',
  summary: 'Convert images to PNG, JPEG or WebP. Location and camera data are removed.',
  category: 'convert',
  icon: 'pictures',
  accepts: { kind: 'image', multiple: true, oneAtATime: true },
  load: () => import('./Tool'),
};
