import { Suspense, useEffect, useState } from 'react';
import { ErrorBoundary } from '@/app/ErrorBoundary';
import { toolComponent } from '@/app/tool-modules';
import { Icon } from '@/components/Icon';
import { Status } from '@/components/Status';
import type { ToolManifest } from '@/features/registry';
import { homeHref } from '@/platform/routes';
import styles from './ToolPage.module.css';

export function ToolPage({ tool }: { tool: ToolManifest }) {
  // Chosen once per visit (App keys this page by tool id): switching from the
  // lazy component to the loaded one mid-visit would remount the tool.
  const [Tool] = useState(() => toolComponent(tool));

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
