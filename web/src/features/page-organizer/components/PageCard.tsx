import { type Dispatch, memo } from 'react';
import { Button } from '@/components/Button';
import { Icon } from '@/components/Icon';
import { Thumbnail } from '@/components/Thumbnail';
import { withViewTransition } from '@/platform/view-transition';
import type { Card, Edit } from '../lib/pages';
import styles from './PageCard.module.css';

/** Drag handlers shared by every card; stable, so they don't re-render the grid. */
export interface Drag {
  start: (at: number, index: number) => void;
  over: (at: number) => void;
  end: () => void;
}

interface Props {
  card: Card;
  /** Position in the grid. */
  at: number;
  /** Cards in the grid, rendered or not. */
  count: number;
  /** Offset and width in pixels: only some cards are rendered, each placed. */
  top: number;
  left: number;
  width: number;
  last: boolean;
  /** Page width over height. */
  aspect: number;
  load: (signal: AbortSignal) => Promise<ImageBitmap>;
  dragging: boolean;
  drag: Drag;
  dispatch: Dispatch<Edit>;
}

/** One page in the organizer. Memoised: an edit re-renders only the cards it changes. */
export const PageCard = memo(function PageCard({
  card,
  at,
  count,
  top,
  left,
  width,
  last,
  aspect,
  load,
  dragging,
  drag,
  dispatch,
}: Props) {
  const n = card.index + 1;
  return (
    <li
      className={styles.card}
      data-item={card.index}
      // Only some cards are in the list: their number in it, for assistive technology.
      aria-setsize={count}
      aria-posinset={at + 1}
      style={{ top, left, width }}
      data-removed={card.removed || undefined}
      data-dragging={dragging || undefined}
      aria-label={`Page ${n}${card.removed ? ', removed' : ''}`}
      draggable
      onDragStart={(e) => {
        e.dataTransfer.effectAllowed = 'move';
        e.dataTransfer.setData('text/plain', String(n));
        drag.start(at, card.index);
      }}
      onDragEnd={drag.end}
      onDragOver={(e) => {
        e.preventDefault();
        drag.over(at);
      }}
      // Without this, Firefox opens the dragged text as a link.
      onDrop={(e) => e.preventDefault()}
    >
      <Thumbnail load={load} aspect={aspect} turns={card.turns} label={`Page ${n}`} />
      <span className={styles.number}>{card.removed ? `Page ${n}, removed` : `Page ${n}`}</span>
      <div className={styles.actions}>
        <Button
          variant="quiet"
          aria-label={`Move page ${n} earlier`}
          disabled={at === 0}
          onClick={(e) => {
            const card = e.currentTarget.closest('li');
            withViewTransition(
              'reorder',
              () => dispatch({ type: 'move', from: at, to: at - 1 }),
              [card, card?.previousElementSibling].filter((el) => el != null),
            );
          }}
        >
          <Icon name="left" />
        </Button>
        <Button
          variant="quiet"
          aria-label={`Turn page ${n} left`}
          onClick={() => dispatch({ type: 'turn', at, delta: -1 })}
        >
          <Icon name="turnLeft" />
        </Button>
        <Button
          variant="quiet"
          aria-label={`Turn page ${n} right`}
          onClick={() => dispatch({ type: 'turn', at, delta: 1 })}
        >
          <Icon name="turnRight" />
        </Button>
        <Button
          variant="quiet"
          aria-label={`${card.removed ? 'Restore' : 'Remove'} page ${n}`}
          onClick={() => dispatch({ type: 'toggle', at })}
        >
          <Icon name={card.removed ? 'restore' : 'close'} />
        </Button>
        <Button
          variant="quiet"
          aria-label={`Move page ${n} later`}
          disabled={last}
          onClick={(e) => {
            const card = e.currentTarget.closest('li');
            withViewTransition(
              'reorder',
              () => dispatch({ type: 'move', from: at, to: at + 1 }),
              [card, card?.nextElementSibling].filter((el) => el != null),
            );
          }}
        >
          <Icon name="right" />
        </Button>
      </div>
    </li>
  );
});
