/**
 * Finds every tool automatically: any folder in features/ with a manifest.ts.
 * Adding or removing a tool never requires editing this file.
 */
import type { Category, ToolManifest } from './types';

const modules = import.meta.glob<ToolManifest>('./*/manifest.ts', {
  eager: true,
  import: 'manifest',
});

export const tools: readonly ToolManifest[] = Object.values(modules).sort((a, b) =>
  a.title.localeCompare(b.title),
);

export const categories: readonly { id: Category; label: string }[] = [
  { id: 'organize', label: 'Organize' },
  { id: 'convert', label: 'Convert' },
  { id: 'security', label: 'Security' },
  { id: 'optimize', label: 'Optimize & edit' },
];

export function findTool(id: string): ToolManifest | undefined {
  return tools.find((tool) => tool.id === id);
}

export type { Category, ToolManifest } from './types';
