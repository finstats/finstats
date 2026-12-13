import { h, icon, debounce, mount, dateTime, TRACKERS } from '../dom.js';
import { api } from '../api.js';
import { readDays, saveDays, rangeLong, can } from '../state.js';
import { replaceQuery } from '../router.js';
import { pageHeader, card, filterBar, dataView, sk, playsTable, pagination, leaveEmptyPage, multiSelect, emptyState, setBusy } from '../components.js';
import { plainTable } from '../tables.js';
import { button } from '../../finui/components/button/button.js';
import { toast } from '../../finui/components/toast/toast.js';
import { openPlayModal } from '../playmodal.js';
import { t } from '../i18n.js';

// Ticked, not chosen: films *and* episodes without music is a question worth being able to ask.
// "All" is nothing ticked rather than one more thing to tick, so it is left out of these.
const METHODS = [
  { value: 'DirectPlay', label: t('play_method.DirectPlay') }, { value: 'DirectStream', label: t('play_method.DirectStream') }, { value: 'Transcode', label: t('play_method.Transcode') },
];
const TYPES = [
  { value: 'Movie', label: t('pages.activity.type.movies') }, { value: 'Episode', label: t('pages.activity.type.episodes') }, { value: 'Audio', label: t('pages.activity.type.music') }, { value: 'Other', label: t('common.other') },
];
// Which tracker a play came from. Only offered for the ones this history actually holds, which the
// answer lists: an install that has never imported anything has nothing to choose between.
const SOURCES = TRACKERS;
const PER_PAGE = 50;

export const loadActivity = (f, signal) => api.get('/activity', { ...f, per_page: PER_PAGE }, { signal });
export const prefetchActivity = ({ query, signal }) => [() => loadActivity(filtersOf(query), signal)];

function filtersOf(q0) {
  return {
    days: readDays(q0),
    user_id: can('see_everyone') ? q0.get('user_id') || '' : '',
    method: q0.get('method') || '',
    type: q0.get('type') || '',
    q: q0.get('q') || '',
    item_id: q0.get('item_id') || '',
    series_id: q0.get('series_id') || '',
    source: q0.get('source') || '',
    sort: q0.get('sort') || '',
    dir: q0.get('dir') || '',
    page: Math.max(1, Number(q0.get('page')) || 1),
    // The trash instead of history (Recently deleted): only for those who may bring a play back.
    deleted: q0.get('deleted') === '1' && can('manage') ? 1 : '',
  };
}

/** Recently deleted: each play with when it goes for good, and the button that brings it back. Not sorted here:
 *  the list is paged, and newest deletion first is the order that matters. */
function trashTable(rows, { showUser, onRestored }) {
  if (!rows.length) return emptyState(t('pages.activity.trash.empty_title'), t('pages.activity.trash.empty_body'));
  const restore = (p) => button({ size: 'sm', type: 'button', onClick: async (e) => {
    const btn = e.currentTarget; // gone from the event once it has been handled
    setBusy(btn, true, t('pages.activity.trash.restoring'));
    try { await api.put(`/activity/${p.id}`, { deleted: false }); toast({ text: t('pages.activity.trash.restored', { title: p.item_name }), tone: 'good' }); onRestored(); }
    catch (err) { setBusy(btn, false); toast({ text: t('pages.activity.trash.restore_failed', { reason: err.message }), tone: 'critical' }); }
  } }, icon('refresh', 13), t('pages.activity.trash.restore'));
  const th = (label, cls) => h('th', { class: cls || null, 'data-nosort': '' }, label);
  return plainTable(h('table', { class: 'fui-data-table trash' },
    h('thead', null, h('tr', null, th(t('plays_table.title')), showUser ? th(t('pages.activity.trash.person')) : null, th(t('pages.activity.trash.played')), th(t('pages.activity.trash.deleted')), th(t('pages.activity.trash.purge_at')), th('', 'r'))),
    h('tbody', null, rows.map((p) => h('tr', { dataset: { id: p.id } },
      h('td', null, p.series_name ? `${p.series_name} · ${p.item_name}` : p.item_name),
      showUser ? h('td', null, p.user_name) : null,
      h('td', null, dateTime(p.started_at)), h('td', null, dateTime(p.deleted_at)), h('td', null, dateTime(p.purge_at)),
      h('td', { class: 'r' }, restore(p)))))));
}

export default function activity(ctx) {
  ctx.title(t('nav.activity'));
  const f = filtersOf(ctx.query);

  const view = h('div');
  const summary = h('p', { class: 'result-count', 'aria-live': 'polite' });
  const dv = dataView({
    container: view, signal: ctx.signal,
    skeleton: () => sk.tableRows(5),
    fetch: () => loadActivity(f, ctx.signal),
    render: (data) => {
      const toPage = (p) => { f.page = p; apply(false); window.scrollTo({ top: 0 }); };
      const leaving = leaveEmptyPage({ shown: data.rows.length, page: f.page, perPage: data.per_page || PER_PAGE, total: data.total }, toPage);
      if (f.deleted) {
        mount(summary, [`${t('pages.activity.trash.summary', { count: data.total })} · `,
          h('a', { href: '#', onClick: (e) => { e.preventDefault(); f.deleted = ''; apply(); } }, t('pages.activity.trash.back'))]);
        return leaving ? null : [trashTable(data.rows, { showUser: can('see_everyone'), onRestored: () => dv.load() }),
          data.total > PER_PAGE ? pagination({ page: data.page || f.page, perPage: data.per_page || PER_PAGE, total: data.total, onPage: toPage }) : null];
      }
      mount(summary, [`${t('terms.play', { count: data.total })} · ${rangeLong(f.days).toLowerCase()}`,
        data.in_trash ? [' · ', h('a', { href: '#', class: 'trash-link', onClick: (e) => { e.preventDefault(); f.deleted = 1; apply(); } },
          icon('trash', 12), ` ${t('pages.activity.recently_deleted', { count: data.in_trash })}`)] : null]);
      renderSources(data.sources);
      return leaving ? null : [
        playsTable(data.rows, { showUser: can('see_everyone'), sort: { key: f.sort, dir: f.dir, onSort: (key, dir) => { f.sort = key; f.dir = dir; apply(); } }, onOpen: (p) => openPlayModal(p, { onDeleted: () => dv.load() }),
          empty: t('pages.activity.empty') }),
        data.total > PER_PAGE ? pagination({ page: data.page || f.page, perPage: data.per_page || PER_PAGE, total: data.total, onPage: toPage }) : null,
      ];
    },
  });

  function apply(resetPage = true) {
    if (resetPage) f.page = 1;
    replaceQuery({ ...f, page: f.page > 1 ? f.page : '' });
    dv.load();
  }

  const search = h('input', { class: 'fui-field__input fui-field__input--search', type: 'search', placeholder: t('pages.activity.search_placeholder'), value: f.q, 'aria-label': t('pages.activity.search_label'), autocomplete: 'off' });
  const onSearch = debounce(() => { f.q = search.value.trim(); apply(); }, 250);
  search.addEventListener('input', onSearch);
  ctx.onCleanup(() => onSearch.cancel());

  // Built from the answer rather than up front, because only the server knows what this history is
  // made of, and rebuilt only when that changes, so tabbing to the control does not lose the focus.
  const sourceSlot = h('div', { class: 'seg-slot' });
  let sourceSig = null;
  function renderSources(present) {
    const held = (Array.isArray(present) ? present : []).filter((s) => SOURCES[s]);
    // Whatever is being filtered on stays offered even where there is none of it, so that a filter
    // somebody arrived with in the address can be seen and cleared rather than silently emptying
    // the page.
    const asked = f.source.split(',').map((x) => x.trim()).filter((x) => SOURCES[x]);
    const list = [...held, ...asked.filter((x) => !held.includes(x))];
    const sig = list.join();
    if (sig === sourceSig) return;
    sourceSig = sig;
    // One tracker, or none: nothing to choose between, so no filter at all.
    mount(sourceSlot, list.length < 2 ? null
      : multiSelect({ label: t('pages.activity.recorded_by'), allLabel: t('pages.activity.all_trackers'), options: list.map((v) => ({ value: v, label: SOURCES[v] })),
        value: f.source, onChange: (v) => { f.source = v; apply(); } }));
  }

  const scopeChip = f.item_id || f.series_id ? h('span', { class: 'fui-chip fui-chip--removable' }, f.series_id ? t('pages.activity.one_series') : t('pages.activity.one_title'),
    h('button', { type: 'button', class: 'fui-chip__x', 'aria-label': t('pages.activity.remove_title_filter'), onClick: (e) => { f.item_id = ''; f.series_id = ''; e.target.closest('.fui-chip').remove(); apply(); } }, icon('x', 12))) : null;

  const filters = filterBar({ days: f.days, userId: f.user_id, signal: ctx.signal,
    onDays: (v) => { f.days = v; saveDays(v); apply(); },
    onUser: (v) => { f.user_id = v; apply(); },
    extra: [
      multiSelect({ label: t('pages.activity.play_method'), allLabel: t('pages.activity.all_methods'), options: METHODS, value: f.method, onChange: (v) => { f.method = v; apply(); } }),
      multiSelect({ label: t('pages.activity.media_type'), allLabel: t('pages.activity.all_types'), options: TYPES, value: f.type, onChange: (v) => { f.type = v; apply(); } }),
      sourceSlot,
      h('div', { class: 'fui-field__search' }, icon('search', 14), search),
      scopeChip,
    ] });

  ctx.root.append(pageHeader(t('nav.activity'), t('pages.activity.sub')), filters, summary,
    card({ cls: 'fui-card--flush', body: view }));
  dv.load();
}
