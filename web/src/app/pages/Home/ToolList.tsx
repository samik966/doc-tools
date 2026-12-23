import { preloadTool } from '@/app/tool-modules';
import type { ToolManifest } from '@/features/registry';
import { toolHref } from '@/platform/routes';
import styles from './Home.module.css';

/** Tools as rows of links; each tool's code starts loading on intent. */
export function ToolList({
  tools: list,
  onOpen,
}: {
  tools: readonly ToolManifest[];
  onOpen?: () => void;
}) {
  return (
    <ul className={styles.list}>
      {list.map((tool) => (
        <li key={tool.id} className={styles.item}>
          <a
            className={styles.row}
            href={toolHref(tool.id)}
            onClick={(e) => {
              // A new tab or window starts without the files: hand them over only for a plain click.
              if (e.button === 0 && !(e.metaKey || e.ctrlKey || e.shiftKey || e.altKey)) onOpen?.();
            }}
            onPointerEnter={() => void preloadTool(tool)}
            onFocus={() => void preloadTool(tool)}
          >
            <span className={styles.name}>{tool.title}</span>
            <span className={styles.summary}>{tool.summary}</span>
          </a>
        </li>
      ))}
    </ul>
  );
}
