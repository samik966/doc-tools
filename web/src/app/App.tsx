import { findTool } from '@/features/registry';
import { homeHref } from '@/platform/routes';
import styles from './App.module.css';
import { BrowserNotice } from './BrowserNotice/BrowserNotice';
import { useRoute } from './hooks/useRoute';
import { Home } from './pages/Home/Home';
import { ToolPage } from './pages/ToolPage/ToolPage';
import { UpdateNotice } from './UpdateNotice/UpdateNotice';

export function App() {
  const tool = findTool(useRoute());

  return (
    <>
      <header className={styles.header}>
        <div className={`${styles.bar} wrap`}>
          <a className={styles.brand} href={homeHref}>
            <svg
              className={styles.mark}
              width="18"
              height="22"
              viewBox="0 0 18 22"
              aria-hidden="true"
            >
              <path
                d="M2 1h9l6 6v13a1 1 0 0 1-1 1H2a1 1 0 0 1-1-1V2a1 1 0 0 1 1-1z"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinejoin="round"
              />
              <path
                d="M5 12h8M5 16h5"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
              />
            </svg>
            Doc Tools
          </a>
          <span className={styles.privacy}>Files stay on this device</span>
        </div>
      </header>
      <BrowserNotice />
      <UpdateNotice />
      <div className="wrap">{tool ? <ToolPage key={tool.id} tool={tool} /> : <Home />}</div>
      <footer className={styles.footer}>
        <div className="wrap">Open source. No accounts, no uploads, no tracking.</div>
      </footer>
    </>
  );
}
