// Patch notes: every release, newest first, straight from CHANGELOG.md.

import { h, icon } from '../dom.js';
import { api } from '../api.js';
import { pageHeader, dataView, emptyState, sk } from '../components.js';
import { jumpBar } from '../../finui/components/jump-bar/jump-bar.js';
import { markVersionSeen } from '../state.js';
import { inline, longDate, days, kindName } from '../changelog-text.js';
import { t } from '../i18n.js';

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

function group(g, current, anchors) {
  const newest = g.releases[0];
  const oldest = g.releases[g.releases.length - 1];
  const running = g.releases.some((r) => r.version === current);
  const n = g.releases.length;
  const dates = days(oldest.started || oldest.date, newest.date);
  const { about, headline } = titleOf(g);
  const articles = g.releases.map((r) => release(r, current, about));
  // Nothing folds: every series stands open and the list of versions is how you get about.
  // A page that hides most of itself behind a click is worse than a long one you can jump around.
  const section = h('section', { class: ['cl-series', running && 'is-current'], dataset: { key: g.key } },
    h('div', { class: 'cl-series-head' },
      h('span', { class: 'cl-series-name mono' }, `v${g.key}`),
      h('span', { class: 'cl-series-range mono' }, n > 1 ? `${oldest.version} – ${newest.version}` : newest.version),
      headline ? h('span', { class: 'cl-series-about' }, inline(headline)) : null,
      h('span', { class: 'cl-series-meta' }, t('pages.changelog.releases', { count: n }), dates ? ` · ${dates}` : '')),
    h('div', { class: 'cl-series-body' }, articles));
  // The newest release of a series sits directly under its own heading, so going to it means
  // going to the series; anything older is scrolled to on its own.
  g.releases.forEach((r, i) => anchors.set(r.version, i === 0 ? section : articles[i]));
  return { key: g.key, section, articles };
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

// Shared with the prefetcher, so a prefetched view has exactly the address the page asks for.
const loadChangelog = (signal) => api.get('/changelog', null, { signal });
export const prefetchChangelog = ({ signal }) => [() => loadChangelog(signal)];

export default function changelogPage(ctx) {
  ctx.title(t('nav.patch_notes'));
  const view = h('div', { class: 'cl-page' });
  ctx.root.append(pageHeader(t('nav.patch_notes'), t('pages.changelog.sub')), view);
  let spy = null;
  ctx.onCleanup(() => spy?.disconnect());
  dataView({
    container: view, signal: ctx.signal,
    skeleton: () => [sk.block(180), sk.block(56), sk.block(56)],
    fetch: () => loadChangelog(ctx.signal),
    render: (d) => {
      markVersionSeen(d.current);
      const releases = d.releases || [];
      if (!releases.length) return emptyState(t('pages.changelog.empty_title'), t('pages.changelog.empty_sub'));

      const anchors = new Map();
      const groups = series(releases);
      const sections = groups.map((g) => group(g, d.current, anchors));
      const list = h('div', { class: 'cl-list' }, sections.map((f) => f.section));

      // The version asked for is the one named until the reader scrolls on: the last ones are too short to reach the top.
      let asked = null;
      const reach = (version) => anchors.get(version)?.scrollIntoView({ behavior: calm() ? 'auto' : 'smooth', block: 'start' });
      const toc = contents(groups, d.current, (key, version) => reach(version));
      const bar = versionBar(releases, groups, d.current, (version) => { asked = version; reach(version); });
      for (const on of ['wheel', 'touchmove', 'keydown']) addEventListener(on, () => { asked = null; }, { passive: true, signal: ctx.signal });
      ctx.onCleanup(() => bar.close());
      // It has a ground of its own only while notes pass under it: the page's is not one flat colour.
      addEventListener('scroll', () => bar.node.classList.toggle('is-stuck', bar.node.getBoundingClientRect().top <= parseFloat(getComputedStyle(bar.node).top) + 1), { passive: true, signal: ctx.signal });

      // Which version is being read, marked in the list, together with the series it belongs to.
      const order = releases.map((r) => r.version);
      const of = new Map(sections.flatMap((f) => f.articles.map((a) => [a.dataset.version, f.key])));
      const onScreen = new Set();
      const narrow = matchMedia('(max-width: 1179px)').matches;   // the bar's layout (app.css): read from just under it
      let at = null;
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
        for (const [k, li] of toc.heads) li.classList.toggle('is-at', k === of.get(at));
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
      for (const f of sections) for (const a of f.articles) spy.observe(a);

      return h('div', { class: 'cl-wrap' }, toc.node, bar.node, list);
    },
  }).load();
}
