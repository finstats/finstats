// What is playing now, as both layouts follow it: one list and one clock (lib/play-clock.ts). The list is pushed over the
// live channel when it changes, and asked for every 5 s only while that is not there. Each layout draws its own cards.

import { useEffect, useRef, useState } from 'react';
import { api, type ApiError, isAbort } from './api';
import { useFollow, useSignal } from './hooks';
import { answered, beat, type PlayClock, shownAt } from './play-clock';
import { type Me, state } from './state';
import type { Session } from './types';

// How many streams the next answer will hold, as last heard: an answer of the block itself, the status bar's count (live on
// every page), or what sign-in said. It belongs to the person it was said to.
let heard: { by: Me | null; count: number } = { by: null, count: 0 };

/** Somebody has just said how many streams this person is shown. */
export function notePlaying(count: number | null | undefined): void {
  heard = { by: state.user, count: count || 0 };
}

/** How many streams to expect before the answer is here. */
export const expectPlaying = (): number => (heard.by === state.user ? heard.count : state.user?.now_playing || 0);

const BEAT_MS = 1000;
const ASK_EVERY_MS = 5000;

export interface NowPlaying {
  /** What is playing, each `position_s` moving a second at a time; undefined until the first answer. */
  sessions: Session[] | undefined;
  /** Why there has been no answer yet. Once there has been one, what is shown stays and is asked for again. */
  failed: ApiError | null;
}

/** What is playing now, for as long as the component is there. */
export function useNowPlaying(): NowPlaying {
  const signal = useSignal();
  const [clocks, setClocks] = useState<PlayClock[]>();
  const [failed, setFailed] = useState<ApiError | null>(null);
  const pushes = useRef(0);

  const show = ({ sessions = [] }: { sessions?: Session[] }) => {
    notePlaying(sessions.length);
    setClocks((was) => answered(was ?? [], sessions));
  };

  // An answer asked for before the live channel last spoke is older than what it said, and the channel speaks only on
  // change: shown after it, a play that had ended would keep its card until something else happened.
  async function ask() {
    const before = pushes.current;
    try {
      const data = await api.get('/now-playing', null, { signal });
      if (before === pushes.current) show(data);
    } catch (e) {
      if (!isAbort(e) && (e as ApiError).status !== 401) setFailed(e as ApiError);
    }
  }
  useEffect(() => { void ask(); }, []);
  useFollow('now_playing', {
    poll: ask,
    every: ASK_EVERY_MS,
    onData: (data) => { pushes.current += 1; show(data); },
  });

  useEffect(() => {
    const timer = setInterval(() => setClocks((was) => was && beat(was)), BEAT_MS);
    return () => clearInterval(timer);
  }, []);

  return { sessions: clocks && shownAt(clocks), failed: clocks ? null : failed };
}
