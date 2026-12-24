import type { ReactNode } from 'react';
import { preloadTool } from '@/app/tool-modules';
import type { ToolManifest } from '@/features/registry';
import { toolHref } from '@/platform/routes';

/** A link to a tool whose code starts loading on intent. */
export function ToolLink({
  tool,
  className,
  onOpen,
  children,
}: {
  tool: ToolManifest;
  className: string | undefined;
  /** Runs on a plain click, before the tool opens. */
  onOpen?: (() => void) | undefined;
  children: ReactNode;
}) {
  return (
    <a
      className={className}
      data-group={tool.category}
      href={toolHref(tool.id)}
      onClick={(e) => {
        // A new tab or window starts without the files: hand them over only for a plain click.
        if (e.button === 0 && !(e.metaKey || e.ctrlKey || e.shiftKey || e.altKey)) onOpen?.();
      }}
      onPointerEnter={() => void preloadTool(tool)}
      onFocus={() => void preloadTool(tool)}
    >
      {children}
    </a>
  );
}
