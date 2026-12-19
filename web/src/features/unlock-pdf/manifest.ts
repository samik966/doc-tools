import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'unlock-pdf',
  title: 'Unlock PDF',
  summary: 'Remove the password and printing, copying or editing limits from a PDF you can open.',
  category: 'security',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
