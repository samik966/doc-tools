import { type KeyboardEvent, useId, useRef, useState } from 'react';
import { type Category, categories, tools } from '@/features/registry';
import styles from './Home.module.css';
import { ToolList } from './ToolList';

type Tab = 'all' | Category;

/** Every tool, grouped, under tabs: All first, then one per group. */
export function ToolTabs() {
  const [tab, setTab] = useState<Tab>('all');
  const id = useId();
  const refs = useRef(new Map<Tab, HTMLButtonElement>());
  /** Choose a tab, bringing it fully into the row's view on phones. */
  const choose = (next: Tab) => {
    setTab(next);
    refs.current.get(next)?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  };
  const groups = categories
    .map((category) => ({
      ...category,
      tools: tools.filter((tool) => tool.category === category.id),
    }))
    .filter((group) => group.tools.length > 0);
  const tabs: { id: Tab; label: string; count: number }[] = [
    { id: 'all', label: 'All', count: tools.length },
    ...groups.map(({ id, label, tools }) => ({ id, label, count: tools.length })),
  ];

  // Arrow keys move between tabs and choose (WAI-ARIA tabs, automatic activation).
  const onKeyDown = (e: KeyboardEvent) => {
    const at = tabs.findIndex((t) => t.id === tab);
    const to =
      e.key === 'ArrowRight'
        ? (at + 1) % tabs.length
        : e.key === 'ArrowLeft'
          ? (at - 1 + tabs.length) % tabs.length
          : e.key === 'Home'
            ? 0
            : e.key === 'End'
              ? tabs.length - 1
              : -1;
    const next = tabs[to];
    if (!next) return;
    e.preventDefault();
    choose(next.id);
    refs.current.get(next.id)?.focus();
  };

  return (
    <>
      <div className={styles.tabs} role="tablist" aria-label="Tool groups" onKeyDown={onKeyDown}>
        {tabs.map((t) => (
          <button
            key={t.id}
            ref={(el) => {
              if (el) refs.current.set(t.id, el);
              else refs.current.delete(t.id);
            }}
            type="button"
            role="tab"
            id={`${id}-${t.id}`}
            className={styles.tab}
            data-group={t.id === 'all' ? undefined : t.id}
            aria-selected={tab === t.id}
            aria-controls={`${id}-panel`}
            tabIndex={tab === t.id ? 0 : -1}
            onClick={() => choose(t.id)}
          >
            {t.label}
            <span className={styles.count}>{t.count}</span>
          </button>
        ))}
      </div>
      <div id={`${id}-panel`} role="tabpanel" aria-labelledby={`${id}-${tab}`}>
        {tab === 'all' ? (
          groups.map((group) => (
            <div key={group.id} className={styles.group}>
              <h3 className={styles.heading}>{group.label}</h3>
              <ToolList tools={group.tools} />
            </div>
          ))
        ) : (
          <ToolList tools={groups.find((group) => group.id === tab)?.tools ?? []} />
        )}
      </div>
    </>
  );
}
