import type { ToolManifest } from '@/features/types';

export const manifest: ToolManifest = {
  id: 'pdf-to-word',
  title: 'PDF to Word',
  summary: 'Turn a PDF into an editable Word document, with its paragraphs and headings.',
  category: 'convert',
  icon: 'textPage',
  accepts: { kind: 'pdf', multiple: false },
  load: () => import('./Tool'),
};
