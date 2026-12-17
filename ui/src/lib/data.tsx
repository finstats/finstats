// How a page gets what it shows. `useData` loads it, `<DataView>` draws it:
//
//   const view = useData((signal) => loadActivity({ days, page }, signal), [days, page]);
//   <DataView view={view} skeleton={<SkeletonRows count={8} />}>
//     {(data) => <PlaysTable rows={data.rows} />}
//   </DataView>
//
// Been here before: what was shown then is there at once, and fresh data replaces it quietly. Another range or filter
// leaves the page as it is until its answer is here, never dimmed, and what it draws goes from there.
//
// A view is known by the GETs its loader makes, so the loader must make them as it is called, not after an await
// (lib/api.ts, recordRequests).

import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ErrorState } from '@/components/ui/error';
import { cn } from '@/finui/cn';
import { ApiError, isAbort, recordRequests, viewCacheGet, viewCacheSet } from './api';
import { useFocusInPlace } from './focus-in-place';
import { useLatest } from './hooks';

// A skeleton that flashes for a few milliseconds is worse than none: only show it when loading is actually slow, and
// once shown keep it long enough to read as deliberate.
const SKELETON_AFTER_MS = 150, SKELETON_FOR_MS = 300;

interface Shown<T> {
  data?: T;
  error?: ApiError;
  /** The first answer is slow enough for a skeleton. */
  waiting: boolean;
  busy: boolean;
  /** The first answer came over the network, and fades in. */
  fresh: boolean;
}

export interface View<T> extends Shown<T> {
  /** Ask again: after a change, or to try once more. */
  reload: () => Promise<void>;
  /** The same answer as the loader gives, pushed rather than asked for (the live channel). */
  show: (data: T) => void;
}

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** Loads now and whenever `deps` change. An answer equal to what is on screen changes nothing. */
export function useData<T>(load: (signal: AbortSignal) => Promise<T>, deps: readonly unknown[] = []): View<T> {
  const [shown, setShown] = useState<Shown<T>>({ waiting: false, busy: true, fresh: false });
  const latest = useLatest(load);
  // What outlives a drawing: the number of the load under way, what is on screen as JSON, and the GETs it came from.
  const [now] = useState(() => ({ turn: 0, json: null as string | null, key: null as string | null, abort: new AbortController() }));

  const [view] = useState(() => {
    const draw = (data: T, more: Partial<Shown<T>> = {}) => {
      const json = JSON.stringify(data);
      const same = json === now.json;
      now.json = json;
      setShown((was) => ({ ...was, waiting: false, error: undefined, ...more, data: same ? was.data : data }));
    };

    async function reload(): Promise<void> {
      const turn = ++now.turn;
      const { result, key } = recordRequests(() => latest.current(now.abort.signal));
      now.key = key;
      const first = now.json === null;
      const remembered = viewCacheGet(key) as T | undefined;
      let skeletonAt = 0;
      let skeleton: ReturnType<typeof setTimeout> | undefined;

      if (remembered !== undefined) draw(remembered, { busy: true });
      else if (first) {
        setShown((was) => ({ ...was, busy: true }));
        skeleton = setTimeout(() => {
          skeletonAt = performance.now();
          setShown((was) => ({ ...was, waiting: true, error: undefined }));
        }, SKELETON_AFTER_MS);
      } else setShown((was) => ({ ...was, busy: true }));

      const over = () => turn !== now.turn || now.abort.signal.aborted;
      try {
        const data = await result;
        clearTimeout(skeleton);
        if (skeletonAt) await wait(SKELETON_FOR_MS - (performance.now() - skeletonAt));
        if (over()) return;
        viewCacheSet(key, data);
        draw(data, { busy: false, ...(now.json === null && { fresh: true }) });
      } catch (e) {
        clearTimeout(skeleton);
        if (isAbort(e) || over()) return;
        if ((e as ApiError).status === 401) return;   // the router is on its way to the sign-in
        now.json = null;
        setShown({ error: e as ApiError, waiting: false, busy: false, fresh: false });
      }
    }

    function show(data: T): void {
      if (now.abort.signal.aborted) return;
      now.turn++;   // whatever load is on its way is older than this
      viewCacheSet(now.key, data);
      draw(data, { busy: false });
    }
    return { reload, show };
  });

  // Before the browser paints: a page seen before opens as it was, not empty for a frame.
  useLayoutEffect(() => { void view.reload(); }, deps);
  useLayoutEffect(() => () => now.abort.abort(), []);
  return { ...shown, ...view };
}

interface DataViewProps<T> {
  view: View<T>;
  /** The shape of what is coming, shown only if it takes a moment. */
  skeleton?: ReactNode;
  className?: string;
  children: (data: T) => ReactNode;
}

/** What a view holds now: nothing, a skeleton, an error to try again from, or `children` of its data. */
export function DataView<T>({ view, skeleton, className, children }: DataViewProps<T>) {
  const { data, error, waiting, busy, fresh, reload } = view;
  // Once: kept, the class would fade it in from nothing again wherever it is put back on the page.
  const [faded, setFaded] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useFocusInPlace(box);
  let inside: ReactNode = null;
  if (error) inside = <ErrorState error={error} onRetry={reload} />;
  else if (data !== undefined) inside = children(data);
  else if (waiting) inside = skeleton;
  return (
    <div
      ref={box}
      className={cn(className, fresh && !faded && 'fade-in') || undefined}
      aria-busy={busy || undefined}
      onAnimationEnd={(e) => { if (e.target === e.currentTarget) setFaded(true); }}
    >
      {inside}
    </div>
  );
}

/** A page past the last one is empty and has no pager to leave it by: its only row was just dealt with, or its address was
 *  kept while the list grew shorter. Goes to the last page there is. True while it does: draw no "nothing here" then. */
export function useLeaveEmptyPage({ shown, page, perPage, total }: { shown: number; page: number; perPage: number; total: number }, onPage: (page: number) => void): boolean {
  const last = Math.max(1, Math.ceil(total / perPage));
  const leaving = !shown && total > 0 && page > last;
  const go = useRef(onPage);
  go.current = onPage;
  useEffect(() => { if (leaving) go.current(last); }, [leaving, last]);
  return leaving;
}
