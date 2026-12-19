import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'protect-pdf',
  title: 'Protect PDF',
  summary: 'Encrypt a PDF with a password (AES-256) and limit printing, copying or editing.',
  category: 'security',
  from: 'PDF',
  to: 'PDF',
  load: () => import('./Tool'),
};
