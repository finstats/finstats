// The Patch notes a chunk at a time, for both layouts' pages. The first answer tells the newest few releases in full and
// lists every version there is; the rest is asked for as the reader gets near it or goes to it, and drawn where it
// belongs. A stretch of releases not yet told is one grey block that fills by itself: nothing is folded and nothing is
// pressed. Drawn whole, the notes were 150 KB and 8,000 elements, and opening the page held a phone for a second.

import { useLayoutEffect, useMemo, useState } from 'react';
import { flushSync } from 'react-dom';
import { api, isAbort } from './api';
import { useLatest } from './hooks';
import type { Prefetch } from './router';
import { shared, useShared } from './store';

/** A release as the list of versions has it. */
export interface Version {
  version: string;
  date?: string | null;
  /** The first day of it, when it was made over several. */
  started?: string | null;
  summary?: string | null;
  /** How many notes it has. */
  notes?: number;
}
/** A release told in full. */
export interface Release extends Omit<Version, 'notes'> { groups: { kind: string; items: string[] }[] }
export interface Changelog { current: string; versions: Version[]; releases: Release[] }

// Shared with the prefetcher, so a prefetched view has exactly the address the page asks for.
export const loadChangelog = (signal?: AbortSignal): Promise<Changelog> => api.get('/changelog', null, { signal });
export const prefetchChangelog: Prefetch = ({ signal }) => [() => loadChangelog(signal)];

const NOTES = 40;   // about what one chunk holds: a few screens of reading, drawn in a few milliseconds
const MOST = 50;    // the most releases one answer tells (changelog.rs)
const REST = 150;   // ms without scrolling before notes are put in above the reader

// ---------------------------------------------------------------- the version in the address

/** The version the address names (`/changelog#v2.3.0`; a bare `#2.3.0` and a heading's own `#cl-2.3.0` are read too).
 *  It is only ever looked up in the list of versions the server gave, never sent anywhere as it stands. */
export function versionNamed(): string {
  try { return decodeURIComponent(location.hash).replace(/^#(cl-|v)?/, ''); } catch { return ''; }
}

/** Says in the address which version is being read (none: the newest), so that Back, a reload and a copied link come
 *  to it now that the page is no longer all there to scroll back into. */
export function nameVersion(version: string | null): void {
  const to = location.pathname + location.search + (version ? `#v${version}` : '');
  if (to === location.pathname + location.search + location.hash) return;
  try { history.replaceState(history.state, '', to); } catch { /* a browser that has had enough of these: the address stays */ }
}

// ---------------------------------------------------------------- the rules

type Stretch = readonly [first: number, last: number];

/** The releases to ask for so that `i` is told, as `[first, last]`: from it towards the older ones until the chunk is
 *  full, then towards the newer ones for the room that is left (`backwards`: the other way about), never outside
 *  `[a, b]`, the stretch not yet told that it lies in. */
export function chunkOf(versions: Pick<Version, 'notes'>[], i: number, [a, b]: Stretch, backwards = false): Stretch {
  let first = i, last = i, notes = versions[i]!.notes || 0;
  const room = () => notes < NOTES && last - first + 1 < MOST;
  const older = () => { while (last < b && room()) notes += versions[++last]!.notes || 0; };
  const newer = () => { while (first > a && room()) notes += versions[--first]!.notes || 0; };
  if (backwards) { newer(); older(); } else { older(); newer(); }
  return [first, last];
}

/** The releases from `a` to `b` in the list of versions, none of them told yet. */
export interface Gap {
  key: string;
  a: number;
  b: number;
  /** Its notes are on their way. */
  busy?: boolean;
  /** It stopped asking: the server could not be reached (`error`, with `retry`), or no longer has these releases. */
  failed?: boolean;
  error?: Error;
  retry?: () => void;
}
/** What stands on the page, in order: a release, or what is not told yet. */
export type Part = { release: Release; gap?: undefined } | { gap: Gap; release?: undefined };

function gapsOf(versions: Version[], told: Map<string, Release>): Gap[] {
  const gaps: Gap[] = [];
  for (let a = 0; a < versions.length; a++) {
    if (told.has(versions[a]!.version)) continue;
    let b = a;
    while (b + 1 < versions.length && !told.has(versions[b + 1]!.version)) b++;
    gaps.push({ key: `${versions[a]!.version} to ${versions[b]!.version}`, a, b });
    a = b;
  }
  return gaps;
}

function partsOf(versions: Version[], told: Map<string, Release>, gaps: Gap[]): Part[] {
  const parts: Part[] = [];
  for (let i = 0; i < versions.length; i++) {
    const gap = gaps.find((g) => g.a === i);
    if (gap) { parts.push({ gap }); i = gap.b; } else parts.push({ release: told.get(versions[i]!.version)! });
  }
  return parts;
}

// ---------------------------------------------------------------- asking for them

/** Where `reach` came to: the release, or the place it would be when it could not be had. */
interface Reached { el: HTMLElement; /** Drawn just now. */ fresh: boolean }

export interface Chunks {
  parts: Part[];
  /** Gives the elements drawn for a release and for a gap; null when they go. */
  holdRelease: (version: string, el: HTMLElement | null) => void;
  holdGap: (key: string, el: HTMLElement | null) => void;
  /** Resolves once that release is drawn (asked for first, if it was not); null for a version there is not. */
  reach: (version: string) => Promise<Reached | null>;
  /** Whether going from here to `el` passes a stretch not yet told. It would fill under a smooth scroll and move what
   *  the scroll is on its way to, so the page goes there in one step instead. */
  gapOnTheWayTo: (el: Element) => boolean;
}

/** The notes of `first`, the page's first answer, and the rest as they come. `onStale` is called when an answer tells
 *  nothing this page listed: the notes changed under it, and the page reads its first answer again. */
export function useChunks(first: Changelog, onStale: () => void): Chunks {
  const stale = useLatest(onStale);
  const [chunks] = useState(() => chunked(first, () => stale.current()));
  const { told, gaps } = useShared(chunks.shown);
  useLayoutEffect(() => chunks.start(), [chunks]);
  return useMemo(() => ({ ...chunks, parts: partsOf(first.versions, told, gaps) }), [told, gaps]);
}

function chunked({ versions, releases }: Changelog, onStale: () => void) {
  const index = new Map(versions.map((v, i) => [v.version, i]));
  const tell = (told: Map<string, Release>) => ({ told, gaps: gapsOf(versions, told) });
  const shown = shared(tell(new Map(releases.map((r) => [r.version, r]))));

  const releaseEls = new Map<string, HTMLElement>();
  const gapEls = new Map<string, HTMLElement>();
  const near = new Set<Element>();
  const over = new AbortController();
  const { signal } = over;
  let watch: IntersectionObserver | null = null;
  let filling = false, scrolledAt = 0, waiting: ReturnType<typeof setTimeout> | undefined;

  /** Watches the page until it is closed. */
  function start() {
    // A stretch fills when it comes within a screen and a half below, or close above: what is read next is there before
    // the reader is. It is never what the browser holds still while the page grows (`overflow-anchor`, app.css), or the
    // notes put in before it would be pushed out of sight above and it would stay in view, filling for ever.
    watch = new IntersectionObserver((entries) => {
      for (const e of entries) { if (e.isIntersecting) near.add(e.target); else near.delete(e.target); }
      fillNear();
    }, { rootMargin: `400px 0px ${Math.round(innerHeight * 1.5)}px 0px` });
    for (const el of gapEls.values()) watch.observe(el);
    addEventListener('scroll', () => { scrolledAt = performance.now(); }, { passive: true, signal });
    return () => { over.abort(); watch?.disconnect(); clearTimeout(waiting); };
  }

  function holdRelease(version: string, el: HTMLElement | null) {
    if (el) releaseEls.set(version, el); else releaseEls.delete(version);
  }
  function holdGap(key: string, el: HTMLElement | null) {
    if (el) {
      gapEls.set(key, el);
      watch?.observe(el);
      return;
    }
    const gone = gapEls.get(key);
    if (!gone) return;
    watch?.unobserve(gone);
    near.delete(gone);
    gapEls.delete(key);
  }

  const restLeft = () => REST - (performance.now() - scrolledAt);
  const rested = () => new Promise<void>((done) => {
    const look = () => { if (restLeft() > 0 && !signal.aborted) setTimeout(look, restLeft() + 10); else done(); };
    look();
  });

  const gapWith = (i: number) => shown.get().gaps.find((g) => g.a <= i && i <= g.b);
  function change(key: string, how: Partial<Gap>) {
    const { told, gaps } = shown.get();
    shown.set({ told, gaps: gaps.map((g) => (g.key === key ? { ...g, ...how } : g)) });
  }

  /** Draws what an answer told. `still`: an element below it that the reader is looking at, which stays where it is. */
  function take(releases: Release[], still?: HTMLElement) {
    const top = still?.getBoundingClientRect().top ?? 0;
    const told = new Map(shown.get().told);
    for (const r of releases) if (index.has(r.version) && !told.has(r.version)) told.set(r.version, r);
    flushSync(() => shown.set(tell(told)));
    // Chromium and Gecko hold it still by themselves and nothing is left to do; WebKit does not.
    const moved = still ? still.getBoundingClientRect().top - top : 0;
    if (moved) scrollBy(0, moved);
  }

  /** Draws an answer asked for so that `i` is told. One that tells no release this page listed means the server no longer
   *  has them (it was updated under an open tab): that stretch stops asking, or it would ask for ever, and the page
   *  starts over. */
  function taken(answer: Partial<Changelog>, i: number, still?: HTMLElement) {
    const releases = answer.releases || [];
    take(releases, still);
    if (releases.some((r) => index.has(r.version))) return;
    const gap = gapWith(i);
    if (gap) change(gap.key, { failed: true });
    onStale();
  }

  const ask = ([from, to]: Stretch): Promise<Partial<Changelog>> =>
    api.get('/changelog', { from: versions[from]!.version, limit: to - from + 1 }, { signal });

  function failed(gap: Gap, error: unknown, again: () => void) {
    const retry = () => { change(gap.key, { failed: false, error: undefined }); again(); };
    change(gap.key, { busy: false, failed: true, error: error as Error, retry });
  }

  async function fill(gap: Gap, backwards: boolean) {
    filling = true;
    change(gap.key, { busy: true });
    try {
      const answer = await ask(chunkOf(versions, backwards ? gap.b : gap.a, [gap.a, gap.b], backwards));
      // Notes put in above the reader move the page under a scroll still on its way: they wait for it to end.
      if (backwards) await rested();
      if (!signal.aborted) taken(answer, gap.a, backwards ? releaseEls.get(versions[gap.b + 1]!.version) : undefined);
    } catch (e) {
      if (!isAbort(e) && !signal.aborted) failed(gap, e, fillNear);
    } finally {
      filling = false;
    }
    fillNear();
  }

  function fillNear() {
    if (filling || signal.aborted) return;
    for (const gap of shown.get().gaps) {
      const el = gapEls.get(gap.key);
      if (gap.failed || !el || !near.has(el)) continue;
      // From which end: the one the reader is at. Above the middle of the screen, they are reading what comes after it.
      const box = el.getBoundingClientRect();
      const backwards = gap.b + 1 < versions.length && (box.top + box.bottom) / 2 < innerHeight / 2;
      if (backwards && restLeft() > 0) {
        clearTimeout(waiting);
        waiting = setTimeout(fillNear, restLeft() + 10);
        continue;
      }
      void fill(gap, backwards);
      return;
    }
  }

  async function reach(version: string): Promise<Reached | null> {
    const i = index.get(version);
    if (i === undefined) return null;
    const drawn = releaseEls.get(version);
    if (drawn) return { el: drawn, fresh: false };
    const gap = gapWith(i);
    if (!gap) return null;
    change(gap.key, { busy: true });
    try {
      const answer = await ask(chunkOf(versions, i, [gap.a, gap.b]));
      if (signal.aborted) return null;
      taken(answer, i);
    } catch (e) {
      const at = gapWith(i);   // another answer may have told a part of it meanwhile
      if (isAbort(e) || signal.aborted || !at) return null;
      failed(at, e, () => { void reach(version); });
      return { el: gapEls.get(at.key)!, fresh: true };
    }
    const el = releaseEls.get(version);
    return el ? { el, fresh: true } : null;
  }

  function gapOnTheWayTo(el: Element): boolean {
    const to = el.getBoundingClientRect().top;
    const from = Math.min(0, to), until = Math.max(0, to);
    return [...gapEls.values()].some((gap) => {
      const box = gap.getBoundingClientRect();
      return box.bottom > from && box.top < until;
    });
  }

  return { shown, start, holdRelease, holdGap, reach, gapOnTheWayTo };
}
