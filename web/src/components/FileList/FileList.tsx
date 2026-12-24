import { useState } from 'react';
import { Button } from '@/components/Button';
import { Icon } from '@/components/Icon';
import { type FileItem, formatBytes } from '@/platform/files';
import { withViewTransition } from '@/platform/view-transition';
import styles from './FileList.module.css';

interface Props {
  items: FileItem[];
  onChange: (items: FileItem[]) => void;
  /** Allow changing the order (drag, or the arrow buttons for keyboard/touch). */
  reorderable?: boolean;
  /** What's wrong with a file, by item id, shown on its row. */
  problems?: ReadonlyMap<string, string> | undefined;
}

function move<T>(list: T[], from: number, to: number): T[] {
  const next = [...list];
  const [item] = next.splice(from, 1);
  if (item !== undefined) next.splice(to, 0, item);
  return next;
}

export function FileList({ items, onChange, reorderable = false, problems }: Props) {
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  if (items.length === 0) return null;

  return (
    <ol className={styles.list} aria-label="Selected files">
      {items.map((item, index) => (
        <li
          key={item.id}
          className={`${styles.row} ${dragIndex === index ? styles.dragging : ''}`}
          draggable={reorderable}
          onDragStart={() => setDragIndex(index)}
          onDragEnd={() => setDragIndex(null)}
          onDragOver={(e) => {
            if (!reorderable || dragIndex === null || dragIndex === index) return;
            e.preventDefault();
            onChange(move(items, dragIndex, index));
            setDragIndex(index);
          }}
        >
          <span className={styles.index}>{index + 1}</span>
          <span className={styles.main}>
            <span className={styles.name} title={item.file.name}>
              {item.file.name}
            </span>
            {problems?.get(item.id) && (
              <span className={styles.problem} role="alert">
                {problems.get(item.id)}
              </span>
            )}
          </span>
          <span className={styles.size}>{formatBytes(item.file.size)}</span>
          {reorderable && (
            <>
              <Button
                variant="quiet"
                aria-label={`Move ${item.file.name} up`}
                disabled={index === 0}
                onClick={(e) => {
                  const row = e.currentTarget.closest('li');
                  withViewTransition(
                    'reorder',
                    () => onChange(move(items, index, index - 1)),
                    [row, row?.previousElementSibling].filter((el) => el != null),
                  );
                }}
              >
                <Icon name="up" />
              </Button>
              <Button
                variant="quiet"
                aria-label={`Move ${item.file.name} down`}
                disabled={index === items.length - 1}
                onClick={(e) => {
                  const row = e.currentTarget.closest('li');
                  withViewTransition(
                    'reorder',
                    () => onChange(move(items, index, index + 1)),
                    [row, row?.nextElementSibling].filter((el) => el != null),
                  );
                }}
              >
                <Icon name="down" />
              </Button>
            </>
          )}
          <Button
            variant="quiet"
            aria-label={`Remove ${item.file.name}`}
            onClick={() => onChange(items.filter((i) => i.id !== item.id))}
          >
            <Icon name="close" />
          </Button>
        </li>
      ))}
    </ol>
  );
}
