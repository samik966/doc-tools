import { useState, useSyncExternalStore } from 'react';
import { Button } from '@/components/Button';
import { applyUpdate, onUpdateReady, updateReady } from '@/platform/offline';
import styles from './UpdateNotice.module.css';

/** Offers a new release once it is installed. Reloading is the person's call: a job may be running. */
export function UpdateNotice() {
  const ready = useSyncExternalStore(onUpdateReady, updateReady, () => false);
  const [later, setLater] = useState(false);
  if (!ready || later) return null;
  return (
    <div className={styles.notice} role="status">
      <div className={`${styles.row} wrap`}>
        <span className={styles.text}>A new version is ready.</span>
        <Button onClick={applyUpdate}>
          Reload
        </Button>
        <Button variant="quiet" onClick={() => setLater(true)}>
          Later
        </Button>
      </div>
    </div>
  );
}
