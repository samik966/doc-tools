import { useEffect, useState } from 'react';
import { DropOverlay } from '@/components/DropOverlay';
import { FilePicker } from '@/components/FilePicker';
import { ToolMark } from '@/components/ToolMark';
import { categories, findTool, tools } from '@/features/registry';
import { useWindowDrop } from '@/hooks/useWindowDrop';
import { DOCX_ACCEPT } from '@/platform/files';
import { takeHandoff } from '@/platform/handoff';
import { COMPUTER_LIMIT, limitText, SMALL_DEVICE_LIMIT } from '@/platform/limits';
import styles from './Home.module.css';
import { Matches } from './Matches';
import paper400 from './paper-400.webp';
import paper800 from './paper-800.webp';
import { ToolLink } from './ToolLink';
import { ToolList } from './ToolList';

/** Tools most visits are for, offered under the picker. */
const POPULAR = ['compress-pdf', 'merge-pdf', 'pdf-to-word', 'word-to-pdf']
  .map(findTool)
  .filter((tool) => tool !== undefined);

/** One transparent pixel: phones skip the picture and download nothing for it. */
const BLANK = 'data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==';

export function Home() {
  const [picked, setPicked] = useState<File[]>([]);
  // A new pick remounts Matches, so nothing from the previous files carries over.
  const [pickId, setPickId] = useState(0);
  const pick = (files: File[]) => {
    setPicked(files);
    setPickId((n) => n + 1);
  };
  const dragging = useWindowDrop(pick);
  // Files parked for a tool that never opened (its chunk failed, or the user came back) are dropped.
  useEffect(() => {
    takeHandoff();
  }, []);

  return (
    <main className={styles.home}>
      <section className={styles.hero} aria-labelledby="home-title">
        <div className={styles.start}>
          <h1 id="home-title" className={styles.headline}>
            PDF, Word and image tools that never upload your files
          </h1>
          <p className={styles.lead}>
            Merge, split, convert, compress, unlock and protect, all inside this browser.
          </p>
          {picked.length > 0 ? (
            <Matches key={pickId} files={picked} onClear={() => setPicked([])} />
          ) : (
            <>
              <FilePicker
                accept={`.pdf,application/pdf,image/*,${DOCX_ACCEPT}`}
                multiple
                label="Choose files"
                hint="PDFs, images or Word documents"
                onFiles={pick}
                limit={false}
              />
              <h2 id="popular" className={styles.popularLabel}>
                Popular tools
              </h2>
              <ul className={styles.popular} aria-labelledby="popular">
                {POPULAR.map((tool) => (
                  <li key={tool.id}>
                    <ToolLink tool={tool} className={styles.shortcut}>
                      <ToolMark icon={tool.icon} group={tool.category} size="sm" />
                      {tool.title}
                    </ToolLink>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
        <picture className={styles.art}>
          <source media="(min-width: 900px)" srcSet={`${paper400} 1x, ${paper800} 2x`} />
          <img src={BLANK} alt="" width={400} height={515} fetchPriority="high" />
        </picture>
      </section>

      <section className={styles.section} aria-labelledby="all-tools">
        <h2 id="all-tools" className={styles.title}>
          All tools
        </h2>
        {categories.map((category) => {
          const list = tools.filter((tool) => tool.category === category.id);
          if (list.length === 0) return null;
          return (
            <div key={category.id} className={styles.group}>
              <h3 className={styles.heading}>{category.label}</h3>
              <ToolList tools={list} />
            </div>
          );
        })}
      </section>

      <section className={styles.section} aria-labelledby="privacy">
        <h2 id="privacy" className={styles.title}>
          How your files stay private
        </h2>
        <dl className={styles.facts}>
          <div>
            <dt>Processed on this device</dt>
            <dd>
              The tools are compiled to WebAssembly and run in this browser tab. Files are read into
              memory and saved back as downloads; nothing is sent to a server.
            </dd>
          </div>
          <div>
            <dt>Text stays text</dt>
            <dd>
              Merging, splitting, numbering or protecting a PDF keeps its text selectable and
              searchable. Pages become images only when you ask for images.
            </dd>
          </div>
          <div>
            <dt>Open source, no account</dt>
            <dd>
              The code is public on <a href="https://github.com/samik966/doc-tools">GitHub</a>.
              There are no accounts and no tracking. Files up to {limitText(COMPUTER_LIMIT)} work on
              a computer, {limitText(SMALL_DEVICE_LIMIT)} on phones and devices with little memory.
            </dd>
          </div>
        </dl>
      </section>

      <DropOverlay active={dragging} />
    </main>
  );
}
