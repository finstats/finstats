// Lists too long to send at once: the next part is asked for as the end comes into view, or at the press of a button.

import { type ReactNode, type Ref, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { ErrorState } from '@/components/ui/error';
import { SkeletonBlock } from '@/components/ui/skeleton';
import { useLatest, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';

// Asked for this long before the end is reached, so that somebody scrolling seldom sees it.
const AHEAD = '600px 0px';

interface Grown<Part> { after: Part; parts: Part[]; busy: boolean; error: unknown }

export interface Endless<Part> {
  /** What there is so far, the first part included. */
  parts: Part[];
  /** The next one is on its way. */
  busy: boolean;
  /** Why the next one did not come. It is only asked for again by `more`. */
  error: unknown;
  more: () => void;
  /** Goes on an element after the list: the one that says it is about to end. */
  end: Ref<HTMLDivElement>;
}

/** Grows a list from its `first` part. `next` fetches what follows the parts there are, or is null at the end. */
export function useEndless<Part>(
  first: Part,
  next: (parts: Part[]) => ((signal: AbortSignal) => Promise<Part>) | null,
): Endless<Part> {
  const signal = useSignal();
  const end = useRef<HTMLDivElement>(null);
  const [grown, setGrown] = useState<Grown<Part>>();
  // Another first part is another list: what came after the old one does not belong to it.
  const { parts, busy, error } = grown?.after === first ? grown : { parts: [first], busy: false, error: null };
  const latestFirst = useLatest(first);
  const fetchNext = next(parts);

  async function more() {
    if (busy || !fetchNext) return;
    const settle = (change: Partial<Grown<Part>>) => {
      if (latestFirst.current !== first || signal.aborted) return;
      setGrown({ after: first, parts, busy: false, error: null, ...change });
    };
    settle({ busy: true });
    try {
      settle({ parts: [...parts, await fetchNext(signal)] });
    } catch (error) {
      settle({ error });
    }
  }

  const latestMore = useLatest(more);
  const watching = !!fetchNext && !error;
  useLayoutEffect(() => {
    if (!watching) return;
    const watcher = new IntersectionObserver(
      (entries) => { if (entries.some((entry) => entry.isIntersecting)) void latestMore.current(); },
      { rootMargin: AHEAD },
    );
    watcher.observe(end.current!);
    return () => watcher.disconnect();
  }, [watching, parts.length, first]);

  return { parts, busy, error, more, end };
}

/** One part of a grid: sixty cards, and how many there are in all. */
export interface GridPart<Item> { items: Item[]; total: number; page_size: number }

export interface EndlessGridProps<Item, Part extends GridPart<Item>> {
  first: Part;
  load: (page: number, signal: AbortSignal) => Promise<Part>;
  /** One card. */
  children: (item: Item) => ReactNode;
}

const known = (parts: GridPart<unknown>[]) => parts.reduce((sum, part) => sum + part.items.length, 0);
/** Nothing follows. An empty part says so too, whatever the count: titles may have left since it was made. */
const isWhole = (parts: GridPart<unknown>[]) => known(parts) >= parts[0]!.total || !parts.at(-1)!.items.length;

/** Posters or portraits, part after part. */
export function EndlessGrid<Item extends { id: string }, Part extends GridPart<Item>>({
  first, load, children,
}: EndlessGridProps<Item, Part>) {
  const { parts, busy, error, more, end } = useEndless(first, (parts) =>
    (isWhole(parts) ? null : (signal) => load(parts.length + 1, signal)));
  const left = first.total - known(parts);

  return (
    <>
      <ul className="fui-media-card__grid titles-grid">
        {/* By its part too: one that moved down the list meanwhile is in two of them. */}
        {parts.flatMap((part, i) => part.items.map((item) => <li key={`${i}:${item.id}`}>{children(item)}</li>))}
      </ul>
      <div ref={end} className="titles-tail">
        <Button
          variant="ghost"
          className="titles-more"
          hidden={isWhole(parts)}
          busy={busy && t('common.loading')}
          onClick={more}
        >
          {t('pages.libraries.show_n_more', { count: Math.min(first.page_size, left) })}
        </Button>
        <div>{!!error && <ErrorState error={error} onRetry={more} />}</div>
      </div>
    </>
  );
}

export function EndlessGridSkeleton() {
  return (
    <ul className="fui-media-card__grid titles-grid">
      {Array.from({ length: 12 }, (_, i) => <li key={i}><SkeletonBlock height={180} /></li>)}
    </ul>
  );
}
