import { toolHref } from '@/app/routes';
import { categories, tools } from '@/features/registry';
import styles from './Home.module.css';

export function Home() {
  return (
    <main className={styles.home}>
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
            <div className={styles.grid}>
              {list.map((tool) => (
                <a
                  key={tool.id}
                  className={styles.card}
                  href={toolHref(tool.id)}
                  // Prefetch the tool's chunk on intent, so opening it is instant.
                  onPointerEnter={() => void tool.load()}
                  onFocus={() => void tool.load()}
                >
                  <span className={styles.formats}>
                    <span className={styles.from}>{tool.from}</span>
                    <span aria-hidden="true">→</span>
                    <span className={styles.to}>{tool.to}</span>
                  </span>
                  <span className={styles.title}>{tool.title}</span>
                  <span className={styles.summary}>{tool.summary}</span>
                </a>
              ))}
            </div>
          </section>
        );
      })}
    </main>
  );
}
