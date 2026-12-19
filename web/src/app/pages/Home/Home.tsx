import { toolHref } from '@/app/routes';
import { categories, tools } from '@/features/registry';
import styles from './Home.module.css';

export function Home() {
  return (
    <main className={styles.home}>
      <div className={styles.intro}>
        <h1 className={styles.headline}>PDF and image tools</h1>
        <p className={styles.lead}>
          Everything runs in this browser. Files are processed on your device and never uploaded.
        </p>
      </div>
      {categories.map((category) => {
        const list = tools.filter((tool) => tool.category === category.id);
        if (list.length === 0) return null;
        return (
          <section
            key={category.id}
            className={styles.group}
            aria-labelledby={`cat-${category.id}`}
          >
            <h2 id={`cat-${category.id}`} className={styles.heading}>
              {category.label}
            </h2>
            <ul className={styles.list}>
              {list.map((tool) => (
                <li key={tool.id} className={styles.item}>
                  <a
                    className={styles.row}
                    href={toolHref(tool.id)}
                    // Prefetch the tool's chunk on intent, so opening it is instant.
                    onPointerEnter={() => void tool.load()}
                    onFocus={() => void tool.load()}
                  >
                    <span className={styles.title}>{tool.title}</span>
                    <span className={styles.summary}>{tool.summary}</span>
                  </a>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </main>
  );
}
