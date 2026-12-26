import type { ComponentType } from 'react';

/** A tool's group on the home page; its mark takes the group's colour. */
export type Category = 'convert' | 'organize' | 'security' | 'optimize';

/** A tool's icon, one of `components/Icon`'s (the app checks it when it draws the mark). */
export type ToolIcon =
  | 'merge'
  | 'split'
  | 'pages'
  | 'extract'
  | 'turnRight'
  | 'pictures'
  | 'pictureToPage'
  | 'pageToPicture'
  | 'textPage'
  | 'typeset'
  | 'lock'
  | 'unlock'
  | 'numbers'
  | 'stamp'
  | 'sign'
  | 'compress'
  | 'shrinkPicture';

/** The files a tool takes, so the home page can offer it for a picked file. */
export interface Accepts {
  kind: 'pdf' | 'image' | 'docx';
  /** Takes several files at once. */
  multiple: boolean;
  /** Processes several files one at a time, so the size limit applies to each (ADR 0013). */
  oneAtATime?: true;
  /** Opens password-protected PDFs; the home page offers only these tools for such a file. */
  locked?: true;
}

/** Everything the app shell needs to list and open a tool. */
export interface ToolManifest {
  /** kebab-case, unique; also the URL: #/<id> */
  id: string;
  title: string;
  /** One sentence, shown in the tool list and under the title. */
  summary: string;
  category: Category;
  /** Shown on the tool's card and page, in its category's colour. */
  icon: ToolIcon;
  accepts: Accepts;
  /** Loads the tool UI as its own chunk. */
  load: () => Promise<{ default: ComponentType }>;
}
