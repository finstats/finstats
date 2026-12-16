// Simple mode's Patch notes: every release since the first, newest first, as plainly as a changelog reads. Each release
// is its version and day (the running one says so), its line of what it is about when it has one, and each kind of
// change named once over a list of its notes. A list of versions in the head jumps to any of them; nothing is folded.
// They are drawn a chunk at a time (changelog-chunks.js): the newest few at once, the rest as the reader gets to it.

import { h, icon } from '../../dom.js';
import { markVersionSeen } from '../../state.js';
import { dataView, emptyState, sk } from '../../components.js';
import { inline, days, kindName } from '../../changelog-text.js';
import { loadChangelog, chunked, versionNamed, nameVersion } from '../../changelog-chunks.js';
import { t } from '../../i18n.js';

export { prefetchChangelog } from '../../changelog-chunks.js';

function release(r, current) {
  return h('section', { class: 'simple-release', id: `v${r.version}` },
    h('h2', { class: 'simple-release__head', tabindex: '-1' },
      h('span', { class: 'simple-release__version' }, r.version),
      r.date ? h('time', { class: 'simple-release__day', dateTime: r.date }, days(r.started || r.date, r.date)) : null,
      r.version === current ? h('span', { class: 'simple-release__now' }, icon('check', 12), t('simple.changelog.running')) : null),
    r.summary ? h('p', { class: 'simple-release__title' }, inline(r.summary)) : null,
    r.groups.filter((g) => g.items.length).map((g) => [
      h('h3', { class: 'simple-release__kind' }, kindName(g.kind)),
      h('ul', { class: 'simple-release__notes' }, g.items.map((note) => h('li', null, inline(note)))),
    ]));
}

export default function changelogPage(ctx) {
  ctx.title(t('nav.patch_notes'));
  let go = () => {};
  const jump = h('select', { class: 'simple-select', id: 'simple-changelog-jump', 'aria-label': t('simple.changelog.jump') }, h('option', { value: '' }, t('simple.changelog.jump')));
  jump.addEventListener('change', () => {
    if (jump.value) go(jump.value);
    jump.value = '';
  });
  const body = h('div', { class: 'simple-panel simple-changelog__body' });
  ctx.root.append(h('div', { id: 'simple-changelog', class: 'simple-changelog' },
    h('div', { class: 'simple-panel-head' }, h('h1', { class: 'simple-page-title' }, icon('tag', 22), t('nav.patch_notes')), h('div', { class: 'simple-head__tools' }, jump)),
    body));
  let drawing = null;    // what one drawing listens with: a newer answer draws the page again
  let opened = false;    // the address names a version once, as the page opens
  ctx.onCleanup(() => drawing?.abort());
  const whole = dataView({
    container: body, signal: ctx.signal, skeleton: () => sk.cardRows(8),
    fetch: () => loadChangelog(ctx.signal),
    render: (d) => {
      const versions = (d && d.versions) || [];
      if (!versions.length) return emptyState(t('simple.changelog.empty_title'), t('simple.changelog.empty_sub'));
      if (d.current) markVersionSeen(d.current);
      drawing?.abort();
      drawing = new AbortController();
      const signal = drawing.signal;
      jump.replaceChildren(jump.firstChild, ...versions.map((r) => h('option', { value: r.version }, r.version === d.current ? t('simple.changelog.running_option', { version: r.version }) : r.version)));
      const list = h('div', { class: 'simple-changelog__list' });
      const sections = versions.map(() => null);
      const notes = chunked({
        first: d, signal, stale: () => whole.load(),
        place: (i, r) => {
          sections[i] = release(r, d.current);
          list.insertBefore(sections[i], sections.find((el, at) => el && at > i) || null);
          return sections[i];
        },
        placeGap: (a, b, el) => { if (sections[a - 1]) sections[a - 1].after(el); else list.prepend(el); },
      });
      let going = 0;   // the last version asked for is the one gone to, whichever answer comes first
      go = async (version) => {
        const mine = ++going;
        const got = await notes.reach(version);
        if (!got || signal.aborted || mine !== going) return;
        got.el.scrollIntoView({ block: 'start' });
        got.el.querySelector('h2')?.focus({ preventScroll: true });
        nameVersion(version === versions[0].version ? null : version);
      };
      // A link to a version (`/changelog#v2.3.0`), a reload or Back: the page opens on it, once it is on the page.
      const named = opened ? '' : versionNamed();
      opened = true;
      if (named !== versions[0].version && versions.some((r) => r.version === named)) requestAnimationFrame(() => { if (!signal.aborted) go(named); });
      return list;
    },
  });
  whole.load();
}
