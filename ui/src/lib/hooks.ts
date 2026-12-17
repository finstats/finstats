// What a page leans on: its title, its own requests' signal, its timers, and the live channel.

import { useEffect, useLayoutEffect, useState } from 'react';
import { isAbort } from './api';
import { t } from './i18n';
import { useLatest } from './latest';
import { follow, type Following } from './live';

export { useLatest, useListener } from './latest';

/** The tab's title while this page is open ("Activity · FinStats"); '' is FinStats alone. */
export function useTitle(title: string | null | undefined): void {
  useEffect(() => { document.title = title ? t('router.page_title', { page: title }) : 'FinStats'; }, [title]);
}

/** A signal that aborts when the component goes: hand it to every request and window listener it starts. */
export function useSignal(): AbortSignal {
  const [abort] = useState(() => new AbortController());
  useLayoutEffect(() => () => abort.abort(), [abort]);
  return abort.signal;
}

/** Calls `fn` every `ms` while the component is there (null: not now), the next turn only once the last has finished.
 *  `visibleOnly`: not while the tab is hidden. */
export function useEvery(fn: () => unknown, ms: number | null, { visibleOnly = false } = {}): void {
  const latest = useLatest(fn);
  useLayoutEffect(() => {
    if (ms == null) return;
    let timer: ReturnType<typeof setTimeout>, over = false;
    const tick = async () => {
      if (!(visibleOnly && document.hidden)) { try { await latest.current(); } catch (e) { if (!isAbort(e)) console.warn(e); } }
      if (!over) timer = setTimeout(tick, ms);
    };
    timer = setTimeout(tick, ms);
    return () => { over = true; clearTimeout(timer); };
  }, [ms, visibleOnly]);
}

/** Follows a topic of the live channel while the component is there (lib/live.ts); a null topic follows nothing. */
export function useFollow(topic: string | null, { poll, every, visibleOnly, onData }: Omit<Following, 'signal'>): void {
  const latest = useLatest({ poll, onData });
  useLayoutEffect(() => {
    if (!topic) return;
    return follow(topic, { poll: () => latest.current.poll(), every, visibleOnly, onData: (data) => latest.current.onData(data) });
  }, [topic, every, visibleOnly]);
}
