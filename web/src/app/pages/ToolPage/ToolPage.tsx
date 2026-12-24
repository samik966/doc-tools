import { Suspense, useEffect, useState } from 'react';
import { ErrorBoundary } from '@/app/ErrorBoundary';
import { toolComponent } from '@/app/tool-modules';
import { UnlockHref } from '@/components/ErrorNotice';
import { Icon } from '@/components/Icon';
import { Status } from '@/components/Status';
import { ToolMark } from '@/components/ToolMark';
import { type ToolManifest, tools } from '@/features/registry';
import { homeHref, toolHref } from '@/platform/routes';
import styles from './ToolPage.module.css';

export function ToolPage({ tool }: { tool: ToolManifest }) {
  // Errors about a password offer the tool that opens protected PDFs.
  const unlock = tools.find((t) => t.accepts.locked && t.id !== tool.id);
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
      <header className={styles.header}>
        <ToolMark icon={tool.icon} group={tool.category} size="lg" />
        <div>
          <h1 className={styles.title}>{tool.title}</h1>
          <p className={styles.summary}>{tool.summary}</p>
        </div>
      </header>
      <ErrorBoundary key={tool.id}>
        <UnlockHref value={unlock && toolHref(unlock.id)}>
          <Suspense fallback={<Status tone="working">Loading tool…</Status>}>
            <Tool />
          </Suspense>
        </UnlockHref>
      </ErrorBoundary>
    </main>
  );
}
