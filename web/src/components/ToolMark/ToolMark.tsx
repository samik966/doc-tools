import { Icon, type IconName } from '@/components/Icon';
import styles from './ToolMark.module.css';

export type ToolGroup = 'organize' | 'convert' | 'security' | 'optimize';

/** A tool's icon on a tile in its group's colour. Decorative: the tool's name says what it is. */
export function ToolMark({
  icon,
  group,
  size = 'md',
}: {
  icon: IconName;
  group: ToolGroup;
  size?: 'sm' | 'md' | 'lg';
}) {
  return (
    <span className={styles.mark} data-group={group} data-size={size}>
      <Icon name={icon} />
    </span>
  );
}
