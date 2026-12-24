import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'word-to-pdf',
  title: 'Word to PDF',
  summary: 'Turn a Word document into a PDF with real, selectable text.',
  category: 'convert',
  icon: 'typeset',
  accepts: { kind: 'docx', multiple: false },
  load: () => import('./Tool'),
};
