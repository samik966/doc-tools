import { findTool } from '@/features/registry';
import styles from './App.module.css';
import { useRoute } from './hooks/useRoute';
import { Home } from './pages/Home/Home';
import { ToolPage } from './pages/ToolPage/ToolPage';

export function App() {
  const tool = findTool(useRoute());

  return (
    <>
      <header className={styles.header}>
        <div className={`${styles.bar} wrap`}>
          <a className={styles.brand} href="#/">
            <svg width="22" height="26" viewBox="0 0 26 30" aria-hidden="true">
              <path d="M3 1h13l7 7v19a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V3a2 2 0 0 1 2-2z" fill="#fff" />
              <path d="M16 1v7h7" fill="#e5484d" />
              <rect x="5" y="16" width="16" height="3" rx="1.5" fill="#e5484d" />
              <rect x="5" y="21" width="11" height="3" rx="1.5" fill="#0b4f8a" />
            </svg>
            Doc Tools
          </a>
          <span className={styles.privacy}>
            <span className={styles.dot} aria-hidden="true" />
            Files never leave this device
          </span>
        </div>
        {!tool && (
          <div className={`${styles.hero} wrap`}>
            <h1 className={styles.headline}>Every PDF job, done right in your browser.</h1>
            <p className={styles.lead}>
              Fast, private and free. Your files are processed on this device by a compiled engine.
              Nothing is uploaded, ever.
            </p>
          </div>
        )}
      </header>
      <div className="wrap">{tool ? <ToolPage tool={tool} /> : <Home />}</div>
      <footer className={styles.footer}>
        <div className="wrap">Open source. No accounts, no uploads, no tracking.</div>
      </footer>
    </>
  );
}
