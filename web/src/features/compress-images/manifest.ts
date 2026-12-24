import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'compress-images',
  title: 'Compress Images',
  summary: 'Make photos and screenshots smaller, with location and camera data removed.',
  category: 'optimize',
  icon: 'shrinkPicture',
  accepts: { kind: 'image', multiple: true, oneAtATime: true },
  load: () => import('./Tool'),
};
