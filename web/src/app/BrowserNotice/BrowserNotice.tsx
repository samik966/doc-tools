import { missingFeatures } from '@/platform/support';
import styles from './BrowserNotice.module.css';

const missing = missingFeatures();

/** Says up front when this browser can't run the tools, rather than failing mid-job. */
export function BrowserNotice() {
  if (missing.length === 0) return null;
  return (
    <div className={styles.notice} role="alert">
      <p className={`${styles.text} wrap`}>
        This browser is missing features some tools need ({missing.join(', ')}). Update it, or use a
        current Chrome, Edge, Firefox or Safari.
      </p>
    </div>
  );
}
