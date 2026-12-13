// Simple mode's history table: every play, a row each, the way a classic stats server lists them. Shared by History and by
// the History tab of a library, a person and a title, each narrowing the same list (`fixed`). Sorted, searched and paged
// on the server: it is a paginated list, so the browser never sorts it.

import { h, icon, debounce, episodeCode, store } from '../dom.js';
import { api } from '../api.js';
import { can } from '../state.js';
import { replaceQuery } from '../router.js';
import { t, tParts } from '../i18n.js';
import { dataView, leaveEmptyPage, segmented, userCombobox, sk } from '../components.js';
import { dataTable } from '../tables.js';
import { pagination } from '../../finui/components/pagination/pagination.js';

const SIZES = [25, 50, 100];
const SIZE_KEY = 'finstats.simplePageSize';
const KINDS = [{ value: '', label: t('simple.history.kind.all') }, { value: 'Movie', label: t('simple.history.kind.movies') }, { value: 'Episode', label: t('simple.history.kind.shows') }, { value: 'Audio', label: t('simple.history.kind.music') }];
const KIND_ICON = { Movie: 'film', Episode: 'tv', Audio: 'music' };

const two = (n) => String(n).padStart(2, '0');
const day = (t) => { const d = new Date(t * 1000); return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`; };
const time = (t) => { const d = new Date(t * 1000); return `${two(d.getHours())}:${two(d.getMinutes())}`; };
const mins = (s) => t('simple.platform.mins', { minutes: Math.round((s || 0) / 60) });

/** How far a play got, drawn as a circle filled that far: empty, a quarter, half, three quarters, whole. */
function done(c) {
  const el = h('span', { class: 'simple-done', role: 'img', 'aria-label': c == null ? t('common.unknown') : t('simple.history.done_aria', { percent: Math.round(c * 100) }), title: c == null ? t('common.unknown') : t('simple.history.done_title', { percent: Math.round(c * 100) }) });
  el.style.setProperty('--done', `${Math.round(Math.min(1, Math.max(0, c || 0)) * 4) * 25}%`);
  return el;
}

function title(p) {
  const kind = h('span', { class: 'simple-kind', dataset: { type: p.item_type || '' }, 'aria-hidden': 'true' }, icon(KIND_ICON[p.item_type] || 'play', 14));
  const code = episodeCode(p.season_number, p.episode_number);
  const words = p.series_name ? `${p.series_name} - ${p.item_name}${code ? ` (${code})` : ''}` : p.item_name || t('common.unknown_item');
  return h('span', { class: 'simple-title' }, kind, p.item_exists !== false && p.item_id ? h('a', { href: `/items/${p.item_id}` }, words) : h('span', null, words));
}

/** The table, for one page of rows; `sort: { key, dir, onSort }`. Columns a person may not see are left out. */
function table(rows, sort) {
  const everyone = can('see_everyone'), network = can('see_network');
  const th = (label, key, first = null) => h('th', { 'data-key': key || null, 'data-first': first, 'data-nosort': key ? null : '' }, label);
  return dataTable(h('table', { class: 'fui-data-table fui-data-table--dense fui-data-table--hover simple-table' },
    h('thead', null, h('tr', null, th(t('simple.history.col.date'), 'when', 'desc'), everyone ? th(t('plays_table.user'), 'user', 'asc') : null, network ? th(t('simple.history.col.ip'), 'ip', 'asc') : null,
      th(t('simple.history.col.platform'), 'client', 'asc'), th(t('simple.history.col.player')), th(t('plays_table.title'), 'title', 'asc'), th(t('simple.history.col.started')), th(t('simple.history.col.paused')), th(t('simple.history.col.stopped')), th(t('simple.history.col.duration'), 'watched', 'desc'), th('', 'progress'))),
    h('tbody', null, rows.map((p) => h('tr', null,
      h('td', { class: 'mono' }, day(p.started_at)),
      everyone ? h('td', null, p.user_id ? h('a', { href: `/users/${p.user_id}` }, p.user_name) : p.user_name) : null,
      network ? h('td', { class: 'mono' }, p.remote_ip || t('simple.history.na')) : null,
      h('td', null, p.client || ''), h('td', null, p.device_name || ''),
      h('td', { class: 'simple-table__title' }, title(p)),
      h('td', { class: 'mono' }, time(p.started_at)), h('td', null, mins(p.paused_s)), h('td', { class: 'mono' }, p.active ? t('simple.history.na') : time(p.ended_at)),
      h('td', null, mins(p.duration_s)), h('td', null, done(p.completion)))))), { server: sort, filter: false });
}

/** A history list: `fixed` narrows it for good (a library, a person, a title), `id` names its search field; the filters a reader may
 *  change are the media kind, the search, the person (with see_everyone, when no person is fixed), the order and the page.
 *  They are kept in the address, as the FinStats layout's Activity keeps its own, so Back from a title finds them again. */
export function historyList(ctx, { id, fixed = {} } = {}) {
  const asked = new URLSearchParams(location.search);
  const anyone = can('see_everyone') && !fixed.user_id;
  const f = { type: KINDS.some((k) => k.value === asked.get('type')) ? asked.get('type') : '', q: asked.get('q') || '', user_id: (anyone && asked.get('user_id')) || '',
    sort: asked.get('sort') || '', dir: asked.get('dir') || '', page: Math.max(1, Number(asked.get('page')) || 1), per_page: SIZES.includes(Number(store.get(SIZE_KEY))) ? Number(store.get(SIZE_KEY)) : 25 };
  /** Ask again after a change; anything but a step to another page starts from the first. The page's own part of the address
   *  (its tab) stays. */
  const apply = (toPage = 1) => {
    f.page = toPage;
    replaceQuery({ ...Object.fromEntries(new URLSearchParams(location.search)), type: f.type, q: f.q, ...(anyone ? { user_id: f.user_id } : {}), sort: f.sort, dir: f.dir, page: f.page > 1 ? f.page : '' });
    view.load();
  };
  const body = h('div');
  const view = dataView({
    container: body, signal: ctx.signal,
    skeleton: () => sk.cardRows(10),
    fetch: () => api.get('/activity', { days: 0, ...fixed, type: f.type || undefined, q: f.q || undefined, user_id: fixed.user_id || f.user_id || undefined,
      sort: f.sort || undefined, dir: f.dir || undefined, page: f.page, per_page: f.per_page }, { signal: ctx.signal }),
    render: (d) => {
      const from = d.total ? (f.page - 1) * f.per_page + 1 : 0, to = Math.min(d.total, f.page * f.per_page);
      if (leaveEmptyPage({ shown: d.rows.length, page: f.page, perPage: f.per_page, total: d.total }, apply)) return null;
      return [
        d.rows.length ? table(d.rows, { key: f.sort, dir: f.dir, onSort: (key, dir) => { f.sort = key; f.dir = dir; apply(); } })
          : h('p', { class: 'simple-empty' }, t('simple.history.empty')),
        h('div', { class: 'simple-table__foot' }, h('span', { class: 'simple-table__count' }, t('simple.history.showing', { from, to, total: d.total })),
          d.total > f.per_page ? pagination({ page: f.page, perPage: f.per_page, total: d.total, onPage: apply }) : null),
      ];
    },
  });
  const size = h('select', { class: 'fui-field__input simple-table__size', 'aria-label': t('simple.history.per_page') }, SIZES.map((n) => h('option', { value: String(n) }, String(n))));
  size.value = String(f.per_page);
  size.addEventListener('change', () => { f.per_page = Number(size.value); store.set(SIZE_KEY, size.value); apply(); });
  const search = h('input', { class: 'fui-field__input simple-table__search', id: `${id}-q`, type: 'search', value: f.q, placeholder: t('search.label'), 'aria-label': t('simple.history.search_aria'), autocomplete: 'off' });
  const onSearch = debounce(() => { f.q = search.value.trim(); apply(); }, 250);
  search.addEventListener('input', onSearch);
  ctx.onCleanup(() => onSearch.cancel());   // or it would write this list's address over the next page's
  const who = anyone
    ? h('div', { class: 'simple-history__who' }, userCombobox({ value: f.user_id, signal: ctx.signal, onChange: (v) => { f.user_id = v; apply(); } })) : null;
  const tools = [who, segmented({ label: t('simple.history.media'), value: f.type, options: KINDS, onChange: (v) => { f.type = v; apply(); } })];
  const bar = h('div', { class: 'simple-table__bar' }, h('label', { class: 'simple-table__show' }, ...tParts('simple.history.show_entries', { size }).map((x) => (typeof x === 'string' ? x.trim() : x)).filter((x) => x !== '')), h('label', { class: 'simple-table__find' }, t('simple.history.search_label'), search));
  view.load();
  return { tools, el: h('div', { class: 'simple-panel' }, bar, body) };
}
