// The Patch notes a chunk at a time, for both layouts' pages. The first answer tells the newest few releases in full and
// lists every version there is; the rest is asked for as the reader gets near it or goes to it, and drawn where it
// belongs. A stretch of releases not yet told is one grey block that fills by itself: nothing is folded and nothing is
// pressed. Drawn whole, the notes were 150 KB and 8,000 elements, and opening the page held a phone for a second.

import { h } from './dom.js';
import { api, isAbort } from './api.js';
import { errorState } from './components.js';
import { t } from './i18n.js';

// Shared with the prefetcher, so a prefetched view has exactly the address the page asks for.
export const loadChangelog = (signal) => api.get('/changelog', null, { signal });
export const prefetchChangelog = ({ signal }) => [() => loadChangelog(signal)];

const NOTES = 40;   // about what one chunk holds: a few screens of reading, drawn in a few milliseconds
const MOST = 50;    // the most releases one answer tells (changelog.rs)
const REST = 150;   // ms without scrolling before notes are put in above the reader

/** The releases to ask for so that `i` is told, as `[first, last]`: from it towards the older ones until the chunk is
 *  full, then towards the newer ones for the room that is left (`backwards`: the other way about), never outside
 *  `[a, b]`, the stretch not yet told that it lies in. */
export function chunkOf(versions, i, [a, b], backwards = false) {
  let first = i, last = i, notes = versions[i].notes || 0;
  const room = () => notes < NOTES && last - first + 1 < MOST;
  const older = () => { while (last < b && room()) notes += versions[++last].notes || 0; };
  const newer = () => { while (first > a && room()) notes += versions[--first].notes || 0; };
  if (backwards) { newer(); older(); } else { older(); newer(); }
  return [first, last];
}

/** The version the address names (`/changelog#v2.3.0`; a bare `#2.3.0` and a heading's own `#cl-2.3.0` are read too).
 *  It is only ever looked up in the list of versions the server gave, never sent anywhere as it stands. */
export function versionNamed() {
  try { return decodeURIComponent(location.hash).replace(/^#(cl-|v)?/, ''); } catch { return ''; }
}

/** Says in the address which version is being read (none: the newest), so that Back, a reload and a copied link come
 *  to it now that the page is no longer all there to scroll back into. */
export function nameVersion(version) {
  const to = location.pathname + location.search + (version ? `#v${version}` : '');
  if (to === location.pathname + location.search + location.hash) return;
  try { history.replaceState(history.state, '', to); } catch { /* a browser that has had enough of these: the address stays */ }
}

/** The notes of `first` (the page's first answer), drawn as they come. `place(i, release)` draws release `i` where it
 *  belongs and answers its element; `placeGap(a, b, el)` puts the block that stands for the releases `a` to `b`, none of
 *  them told yet, where they will be. Answers `{ versions, reach(version), gapOnTheWayTo(el) }`: `reach` resolves to
 *  `{ el, fresh }` once that release is drawn (asked for first, if it was not), `fresh` when it was drawn just now.
 *  `stale()` is called when an answer tells nothing this page listed: the notes changed under it, and the page reads its
 *  first answer again. */
export function chunked({ first, signal, place, placeGap, stale = () => {} }) {
  const versions = first.versions || [];
  const index = new Map(versions.map((v, i) => [v.version, i]));
  const drawn = versions.map(() => null);
  const near = new Set();
  let gaps = [];
  let filling = false, scrolledAt = 0, waiting = 0;

  // A stretch fills when it comes within a screen and a half below, or close above: what is read next is there before
  // the reader is. It is never what the browser holds still while the page grows (`overflow-anchor`, app.css), or the
  // notes put in before it would be pushed out of sight above and it would stay in view, filling for ever.
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) { if (e.isIntersecting) near.add(e.target); else near.delete(e.target); }
    fillNear();
  }, { rootMargin: `400px 0px ${Math.round(innerHeight * 1.5)}px 0px` });
  signal.addEventListener('abort', () => { io.disconnect(); clearTimeout(waiting); });
  addEventListener('scroll', () => { scrolledAt = performance.now(); }, { passive: true, signal });
  const rested = () => new Promise((done) => {
    const look = () => { const left = REST - (performance.now() - scrolledAt); if (left > 0 && !signal.aborted) setTimeout(look, left + 10); else done(); };
    look();
  });

  // Not FinUI's skeleton: that one says a view is still loading, and this stands in a page that has loaded. It is still
  // until its own chunk is on the way (`aria-busy`, app.css).
  const bones = () => [h('span', { class: 'cl-gap-line' }), h('span', { class: 'cl-gap-block' })];
  function regap() {
    gaps = [];
    for (let a = 0; a < versions.length; a++) {
      if (drawn[a]) continue;
      let b = a;
      while (b + 1 < versions.length && !drawn[b + 1]) b++;
      const el = h('div', { class: 'cl-gap', role: 'note', 'aria-label': t('changelog_text.more') }, bones());
      gaps.push({ a, b, el, failed: false });
      placeGap(a, b, el);
      io.observe(el);
      a = b;
    }
  }

  /** Draws what an answer told. `still`: an element below it that the reader is looking at, which stays where it is. */
  function take(releases, still = null) {
    const top = still ? still.getBoundingClientRect().top : 0;
    for (const g of gaps) { io.unobserve(g.el); near.delete(g.el); g.el.remove(); }
    for (const r of releases) {
      const i = index.get(r.version);
      if (i != null && !drawn[i]) drawn[i] = place(i, r);
    }
    regap();
    // Chromium and Gecko hold it still by themselves and nothing is left to do; WebKit does not.
    const moved = still ? still.getBoundingClientRect().top - top : 0;
    if (moved) scrollBy(0, moved);
  }

  /** Draws an answer asked for so that `i` is told. One that tells no release this page listed means the server no longer
   *  has them (it was updated under an open tab): that stretch stops asking, or it would ask for ever, and the page
   *  starts over. */
  function taken(told, i, still = null) {
    const releases = told.releases || [];
    take(releases, still);
    if (releases.some((r) => index.has(r.version))) return;
    const gap = gaps.find((g) => g.a <= i && i <= g.b);
    if (gap) gap.failed = true;
    stale();
  }

  const ask = ([from, to]) => api.get('/changelog', { from: versions[from].version, limit: to - from + 1 }, { signal });

  function failed(gap, error, again) {
    gap.failed = true;
    gap.el.removeAttribute('aria-busy');
    gap.el.replaceChildren(errorState(error, () => { gap.failed = false; gap.el.replaceChildren(...bones()); again(); }));
  }

  async function fill(gap, backwards) {
    filling = true;
    gap.el.setAttribute('aria-busy', 'true');
    try {
      const told = await ask(chunkOf(versions, backwards ? gap.b : gap.a, [gap.a, gap.b], backwards));
      // Notes put in above the reader move the page under a scroll still on its way: they wait for it to end.
      if (backwards) await rested();
      if (!signal.aborted) taken(told, gap.a, backwards ? drawn[gap.b + 1] : null);
    } catch (e) {
      if (!isAbort(e) && !signal.aborted) failed(gap, e, fillNear);
    } finally {
      filling = false;
    }
    fillNear();
  }

  function fillNear() {
    if (filling || signal.aborted) return;
    for (const gap of gaps) {
      if (gap.failed || !near.has(gap.el)) continue;
      // From which end: the one the reader is at. Above the middle of the screen, they are reading what comes after it.
      const box = gap.el.getBoundingClientRect();
      const backwards = !!drawn[gap.b + 1] && (box.top + box.bottom) / 2 < innerHeight / 2;
      const left = backwards ? REST - (performance.now() - scrolledAt) : 0;
      if (left > 0) { clearTimeout(waiting); waiting = setTimeout(fillNear, left + 10); continue; }
      fill(gap, backwards);
      return;
    }
  }

  async function reach(version) {
    const i = index.get(version);
    if (i == null) return null;
    if (drawn[i]) return { el: drawn[i], fresh: false };
    const within = () => gaps.find((g) => g.a <= i && i <= g.b);
    const gap = within();
    if (!gap) return null;
    gap.el.setAttribute('aria-busy', 'true');
    try {
      const told = await ask(chunkOf(versions, i, [gap.a, gap.b]));
      if (signal.aborted) return null;
      taken(told, i);
    } catch (e) {
      if (isAbort(e) || signal.aborted) return null;
      const at = within();
      if (!at) return null;
      failed(at, e, () => reach(version));
      return { el: at.el, fresh: true };
    }
    return drawn[i] ? { el: drawn[i], fresh: true } : null;
  }

  /** Whether going from here to `el` passes a stretch not yet told. It would fill under a smooth scroll and move what the
   *  scroll is on its way to, so the page goes there in one step instead. */
  function gapOnTheWayTo(el) {
    const to = el.getBoundingClientRect().top;
    const from = Math.min(0, to), until = Math.max(0, to);
    return gaps.some((g) => { const box = g.el.getBoundingClientRect(); return box.bottom > from && box.top < until; });
  }

  take(first.releases || []);
  return { versions, reach, gapOnTheWayTo };
}
