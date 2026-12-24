import { ToolMark } from '@/components/ToolMark';
import type { ToolManifest } from '@/features/registry';
import styles from './Home.module.css';
import { ToolLink } from './ToolLink';

/** Tools as cards; each tool's code starts loading on intent. */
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
          <ToolLink tool={tool} className={styles.card} onOpen={onOpen}>
            <ToolMark icon={tool.icon} group={tool.category} />
            <span className={styles.text}>
              <span className={styles.name}>{tool.title}</span>
              <span className={styles.summary}>{tool.summary}</span>
            </span>
          </ToolLink>
        </li>
      ))}
    </ul>
  );
}
