import { type ComponentType, type LazyExoticComponent, lazy, Suspense, useEffect } from 'react';
import { ErrorBoundary } from '@/app/ErrorBoundary';
import { homeHref } from '@/app/routes';
import { Icon } from '@/components/Icon';
import { Status } from '@/components/Status';
import type { ToolManifest } from '@/features/registry';
import styles from './ToolPage.module.css';

const loaded = new Map<string, LazyExoticComponent<ComponentType>>();
const lazyTool = (tool: ToolManifest) => {
  let component = loaded.get(tool.id);
  if (!component) {
    component = lazy(tool.load);
    loaded.set(tool.id, component);
  }
  return component;
};

export function ToolPage({ tool }: { tool: ToolManifest }) {
  const Tool = lazyTool(tool);

  useEffect(() => {
    document.title = `${tool.title} – Doc Tools`;
    window.scrollTo(0, 0);
    return () => {
      document.title = 'Doc Tools';
    };
  }, [tool]);

  return (
    <main className={styles.page}>
      <a className={styles.back} href={homeHref}>
        <Icon name="left" />
        All tools
      </a>
      <h1 className={styles.title}>{tool.title}</h1>
      <p className={styles.summary}>{tool.summary}</p>
      <ErrorBoundary key={tool.id}>
        <Suspense fallback={<Status tone="working">Loading tool…</Status>}>
          <Tool />
        </Suspense>
      </ErrorBoundary>
    </main>
  );
}
