// Patch notes: every release, newest first, straight from CHANGELOG.md, drawn a chunk at a time (changelog-chunks.js):
// the newest few at once, the rest as the reader gets near it or goes to it by the list of versions.

import { h, icon } from '../dom.js';
import { pageHeader, dataView, emptyState, sk } from '../components.js';
import { jumpBar } from '../../finui/components/jump-bar/jump-bar.js';
import { markVersionSeen } from '../state.js';
import { inline, longDate, days, kindName } from '../changelog-text.js';
import { loadChangelog, chunked, versionNamed, nameVersion } from '../changelog-chunks.js';
import { t } from '../i18n.js';

export { prefetchChangelog } from '../changelog-chunks.js';

const KINDS = {
  Added: { icon: 'plus', cls: 'cl-added' },
  Changed: { icon: 'sliders', cls: 'cl-changed' },
  Security: { icon: 'shield', cls: 'cl-security' },
  Performance: { icon: 'gauge', cls: 'cl-performance' },
  Stability: { icon: 'anchor', cls: 'cl-stability' },
  Fixed: { icon: 'check', cls: 'cl-fixed' },
  Removed: { icon: 'x', cls: 'cl-removed' },
};

const calm = () => typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;

// Every note is a row of its own with its kind named before it, as Zen's release notes do it: no bullets,
// one column of kinds down the left, so a reader looking for what was fixed reads straight down it.
// The heading names the group for a screen reader (each row's own name is hidden from it, or every line
// would say "Added" again), and on a phone, which has no room for the column, it is what is read.
function notes(g) {
  const k = KINDS[g.kind] || KINDS.Changed;
  return h('section', { class: 'cl-group' },
    h('h3', { class: ['cl-kind', k.cls] }, icon(k.icon, 14), kindName(g.kind)),
    h('ul', { class: 'cl-items' }, g.items.map((it) => h('li', null,
      h('span', { class: ['cl-tag', k.cls], 'aria-hidden': 'true' }, icon(k.icon, 14), h('span', null, kindName(g.kind))),
      h('span', { class: 'cl-text' }, words(it))))));
}

/** A note that opens on a bold name and a colon: on a phone the name is a line of its own and the colon goes (app.css). */
function words(note) {
  const m = /^(\*\*.+?\*\*)(\s?[:：]\s*)(.+)$/s.exec(note);
  return m ? [h('span', { class: 'cl-lead' }, inline(m[1]), h('span', { class: 'cl-colon' }, m[2])), h('span', { class: 'cl-rest' }, inline(m[3]))] : inline(note);
}

function release(r, current, about) {
  const running = r.version === current;
  // The series' heading already says what its x.y.0 is called; said twice it reads as a stutter.
  const summary = r.summary && r.summary.trim() !== about ? r.summary : null;
  return h('article', { class: ['cl-release', running && 'is-current'], 'aria-labelledby': `cl-${r.version}`, dataset: { version: r.version } },
    h('header', { class: 'cl-head' },
      h('h2', { class: 'cl-version mono', id: `cl-${r.version}` }, 'v' + r.version),
      running ? h('span', { class: 'fui-chip cl-running' }, icon('check', 12), t('pages.changelog.running')) : null,
      r.date ? h('time', { class: 'cl-date', dateTime: r.date }, days(r.started || r.date, r.date)) : null),
    summary ? h('p', { class: 'cl-summary' }, inline(summary)) : null,
    // On a phone the series has no heading of its own: its x.y.0 carries the title.
    about && r.summary && !summary ? h('p', { class: 'cl-summary cl-about', 'aria-hidden': 'true' }, inline(about)) : null,
    (r.groups || []).filter((g) => g.items && g.items.length).map(notes));
}

/** Releases of one minor series (0.7.0 … 0.7.3) fold into one group, newest series first. */
function series(releases) {
  const groups = [];
  for (const r of releases) {
    const key = String(r.version).split('.').slice(0, 2).join('.');
    const last = groups[groups.length - 1];
    if (last && last.key === key) last.releases.push(r); else groups.push({ key, releases: [r] });
  }
  return groups;
}

/** What a series was about, from its x.y.0 release; else from its newest. A title line carries no full stop, so it is
 *  taken whole; anything that is a sentence gives only its first, so a headline is never an introduction cut off. */
function titleOf(g) {
  const about = (g.releases[g.releases.length - 1].summary || g.releases[0].summary || '').trim();
  return { about, headline: (about.match(/^.+?[.!?](?=\s|$)/) || [about])[0] };
}

/** A series' heading and the place its releases are drawn in, from the list of versions alone: it stands as soon as one
 *  of them is drawn, and says how many there are and what they were about whichever that one is. */
function seriesSection(g, current) {
  const newest = g.releases[0];
  const oldest = g.releases[g.releases.length - 1];
  const running = g.releases.some((r) => r.version === current);
  const n = g.releases.length;
  const dates = days(oldest.started || oldest.date, newest.date);
  const { headline } = titleOf(g);
  // Nothing folds: every series stands open and the list of versions is how you get about.
  // A page that hides most of itself behind a click is worse than a long one you can jump around.
  const body = h('div', { class: 'cl-series-body' });
  const section = h('section', { class: ['cl-series', running && 'is-current'], dataset: { key: g.key } },
    h('div', { class: 'cl-series-head' },
      h('span', { class: 'cl-series-name mono' }, `v${g.key}`),
      h('span', { class: 'cl-series-range mono' }, n > 1 ? `${oldest.version} – ${newest.version}` : newest.version),
      headline ? h('span', { class: 'cl-series-about' }, inline(headline)) : null,
      h('span', { class: 'cl-series-meta' }, t('pages.changelog.releases', { count: n }), dates ? ` · ${dates}` : '')),
    body);
  return { section, body };
}

/** The list beside the notes: every series, every version, one click to any of them. */
function contents(groups, current, go) {
  const rows = new Map();
  const heads = new Map();
  const node = h('nav', { class: 'cl-toc', 'aria-label': t('pages.changelog.versions') },
    h('p', { class: 'cl-toc-title' }, t('pages.changelog.versions')),
    h('ul', { class: 'cl-toc-list' }, groups.map((g) => {
      const head = h('button', { type: 'button', class: 'cl-toc-head', onClick: () => go(g.key, g.releases[0].version) },
        h('span', { class: 'cl-toc-key mono' }, `v${g.key}`),
        h('span', { class: 'cl-toc-n' }, String(g.releases.length)));
      const li = h('li', { class: 'cl-toc-series' }, head,
        h('ul', { class: 'cl-toc-vers' }, g.releases.map((r) => {
          const b = h('button', { type: 'button', class: ['cl-toc-ver', 'mono', r.version === current && 'is-running'], onClick: () => go(g.key, r.version) }, r.version);
          rows.set(r.version, b);
          return h('li', null, b);
        })));
      heads.set(g.key, li);
      return li;
    })));
  return { node, rows, heads };
}

/** Where the list does not fit beside the notes: FinUI's jump bar, which stays at the top. `go(version)` scrolls to one. */
function versionBar(releases, groups, current, go) {
  const bar = jumpBar({ label: t('pages.changelog.versions'), newer: t('pages.changelog.newer'), older: t('pages.changelog.older'), value: releases[0].version, onPick: go,
    groups: groups.map((g) => ({ title: h('span', null, inline(titleOf(g).headline)),
      items: g.releases.map((r) => ({ key: r.version, label: 'v' + r.version, note: r.date ? longDate(r.date) : '', mark: r.version === current ? t('pages.changelog.running') : null })) })) });
  return { node: h('div', { class: 'cl-bar' }, bar.el), show: bar.show, close: bar.close };
}

export default function changelogPage(ctx) {
  ctx.title(t('nav.patch_notes'));
  const view = h('div', { class: 'cl-page' });
  ctx.root.append(pageHeader(t('nav.patch_notes'), t('pages.changelog.sub')), view);
  let spy = null;
  let drawing = null;    // what one drawing listens with: a newer answer draws the page again
  let opened = false;    // the address names a version once, as the page opens
  ctx.onCleanup(() => { spy?.disconnect(); drawing?.abort(); });
  const whole = dataView({
    container: view, signal: ctx.signal,
    skeleton: () => [sk.block(180), sk.block(56), sk.block(56)],
    fetch: () => loadChangelog(ctx.signal),
    render: (d) => {
      markVersionSeen(d.current);
      const versions = d.versions || [];
      if (!versions.length) return emptyState(t('pages.changelog.empty_title'), t('pages.changelog.empty_sub'));
      drawing?.abort();
      drawing = new AbortController();
      const signal = drawing.signal;

      // The whole page's frame comes from the list of versions: its series, their headings, the list beside the notes.
      // The notes themselves are drawn into it as they are told.
      const groups = series(versions);
      const groupOf = new Map(groups.flatMap((g) => g.releases.map((r) => [r.version, g])));
      const order = versions.map((r) => r.version);
      const list = h('div', { class: 'cl-list' });
      const sections = new Map();   // a series' key → its section, once one of its releases is drawn
      const articles = new Map();   // a version → its article, once drawn

      // Which version is being read, marked in the list, together with the series it belongs to.
      const onScreen = new Set();
      const narrow = matchMedia('(max-width: 1179px)').matches;   // the bar's layout (app.css): read from just under it
      // The version asked for is the one named until the reader scrolls on: the last ones are too short to reach the top.
      let asked = null;
      let at = null;
      let naming = 0;
      spy?.disconnect();
      spy = new IntersectionObserver((entries) => {
        for (const e of entries) {
          if (e.isIntersecting) onScreen.add(e.target.dataset.version); else onScreen.delete(e.target.dataset.version);
        }
        const top = order.find((v) => onScreen.has(v)) || null;
        if (top && !asked) bar.show(top);
        if (top === at) return;
        if (at) toc.rows.get(at)?.classList.remove('is-at');
        at = top;
        // The address follows, a moment behind: a scroll past ten versions names the one it stops at.
        clearTimeout(naming);
        naming = setTimeout(() => { if (!signal.aborted && (asked || at)) nameVersion((asked || at) === order[0] ? null : asked || at); }, 400);
        for (const [k, li] of toc.heads) li.classList.toggle('is-at', k === groupOf.get(at)?.key);
        const row = at && toc.rows.get(at);
        if (!row) return;
        row.classList.add('is-at');
        // Keep that row in view without ever moving the page: only the list itself scrolls.
        const box = toc.node;
        if (box.scrollHeight <= box.clientHeight) return;
        const r = row.getBoundingClientRect();
        const b = box.getBoundingClientRect();
        if (r.top < b.top + 4) box.scrollTop += r.top - b.top - 4;
        else if (r.bottom > b.bottom - 4) box.scrollTop += r.bottom - b.bottom + 4;
      }, { rootMargin: narrow ? '-120px 0px -60% 0px' : '-12% 0px -72% 0px' });
      signal.addEventListener('abort', () => clearTimeout(naming));

      const sectionOf = (g) => {
        if (!sections.has(g.key)) {
          const made = seriesSection(g, d.current);
          const after = groups.slice(groups.indexOf(g) + 1).find((x) => sections.has(x.key));
          list.insertBefore(made.section, after ? sections.get(after.key).section : null);
          sections.set(g.key, made);
        }
        return sections.get(g.key);
      };
      const notes = chunked({
        first: d, signal, stale: () => whole.load(),
        place: (i, r) => {
          const g = groupOf.get(r.version);
          const article = release(r, d.current, titleOf(g).about);
          const after = g.releases.slice(g.releases.findIndex((x) => x.version === r.version) + 1).find((x) => articles.has(x.version));
          sectionOf(g).body.insertBefore(article, after ? articles.get(after.version) : null);
          articles.set(r.version, article);
          spy.observe(article);
          return article;
        },
        // What is not told yet stands where it will be: after the last release drawn of its series when it is the rest
        // of one, before the first when it is the start of one, and between two series otherwise.
        placeGap: (a, b, el) => {
          const before = versions[a - 1], after = versions[b + 1];
          const [first, last] = [groupOf.get(versions[a].version), groupOf.get(versions[b].version)];
          if (before && groupOf.get(before.version) === first) articles.get(before.version).after(el);
          else if (after && first === last && groupOf.get(after.version) === last) articles.get(after.version).before(el);
          else if (before) sections.get(groupOf.get(before.version).key).section.after(el);
          else list.prepend(el);
        },
      });

      // The newest release of a series sits directly under its own heading, so going to it means
      // going to the series; anything older is scrolled to on its own.
      let going = 0;   // the last version asked for is the one gone to, whichever answer comes first
      const reach = async (version) => {
        const mine = ++going;
        const got = await notes.reach(version);
        if (!got || signal.aborted || mine !== going) return;
        const g = groupOf.get(version);
        const to = got.el === articles.get(version) && g.releases[0].version === version ? sections.get(g.key).section : got.el;
        // In one step where the way there is not all drawn: a slide over notes that are not there shows nothing of them.
        to.scrollIntoView({ behavior: calm() || got.fresh || notes.gapOnTheWayTo(to) ? 'auto' : 'smooth', block: 'start' });
      };
      const toc = contents(groups, d.current, (key, version) => reach(version));
      const bar = versionBar(versions, groups, d.current, (version) => { asked = version; reach(version); });
      for (const on of ['wheel', 'touchmove', 'keydown']) addEventListener(on, () => { asked = null; }, { passive: true, signal });
      signal.addEventListener('abort', () => bar.close());
      // It has a ground of its own only while notes pass under it: the page's is not one flat colour.
      addEventListener('scroll', () => bar.node.classList.toggle('is-stuck', bar.node.getBoundingClientRect().top <= parseFloat(getComputedStyle(bar.node).top) + 1), { passive: true, signal });

      // A link to a version (`/changelog#v2.3.0`), a reload or Back: the page opens on it, once it is on the page.
      const named = opened ? '' : versionNamed();
      opened = true;
      if (order.includes(named) && named !== order[0]) requestAnimationFrame(() => { if (!signal.aborted) { asked = named; bar.show(named); reach(named); } });

      return h('div', { class: 'cl-wrap' }, toc.node, bar.node, list);
    },
  });
  whole.load();
}
