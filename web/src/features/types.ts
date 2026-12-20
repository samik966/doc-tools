import type { ComponentType } from 'react';

export type Category = 'convert' | 'organize' | 'security' | 'optimize';

/** Everything the app shell needs to list and open a tool. */
export interface ToolManifest {
  /** kebab-case, unique; also the URL: #/<id> */
  id: string;
  title: string;
  /** One sentence, shown in the tool list and under the title. */
  summary: string;
  category: Category;
  /** Loads the tool UI as its own chunk. */
  load: () => Promise<{ default: ComponentType }>;
}
