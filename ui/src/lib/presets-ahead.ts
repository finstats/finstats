// The other ranges of a page, fetched before anybody asks: once the page has settled, one after another while the browser
// is idle, into the same view cache useData() reads. Pressing one then shows it at once, and asks again behind it.

import { useEffect } from 'react';
import { onViewCacheCleared, recordRequests, shareRequestsOf, viewCacheSet } from './api';
import { useLatest } from './latest';
import { type Period, RANGES } from './period';
import { frugal, idle, visible } from './prefetch';

/** One fetched this recently is not fetched again. */
const FRESH_MS = 60_000;
/** A server that needs this long for one is not asked for the next: they come dearest last, and nobody has asked. */
const SLOW_MS = 3_000;
const fetched = new Map<string, number>();
onViewCacheCleared(() => fetched.clear());

/**
 * `load` is the page's own loader, given a range; `shown` is the one on the page. It begins when the page has its answer
 * (`settled`), and begins again when `of` becomes another: whose plays, and whatever else the page is narrowed by.
 */
export function usePresetsAhead(
  { settled, shown, of = '' }: { settled: boolean; shown: Period; of?: string },
  load: (days: number, signal: AbortSignal) => Promise<unknown>,
): void {
  const latest = useLatest(load);
  const onPage = useLatest(shown);

  useEffect(() => {
    if (!settled || frugal()) return;
    const abort = new AbortController();
    const { signal } = abort;
    shareRequestsOf(signal);   // a range pressed while it is on its way waits for that answer

    async function fetchThem() {
      for (const { value } of RANGES) {
        const name = `${location.pathname} ${of} ${value}`;
        if (value === onPage.current || Date.now() - (fetched.get(name) ?? 0) < FRESH_MS) continue;
        await visible();
        await idle();
        if (signal.aborted) return;
        const asked = Date.now();
        fetched.set(name, asked);
        const { result, key } = recordRequests(() => latest.current(value, signal));
        try {
          viewCacheSet(key, await result);
          if (Date.now() - asked > SLOW_MS) return;
        } catch {
          fetched.delete(name);   // the page itself will say what is wrong, if it is asked for
          return;
        }
      }
    }
    void fetchThem();
    return () => abort.abort();
  }, [settled, of]);
}
