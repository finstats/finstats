// /people: everybody credited in the libraries, actors and directors alike, the way a library's "everything in it" lists
// its titles: a grid of portraits by name, searched and sorted on the server, sixty at a time, the next sixty arriving as
// the end of the grid comes into view (or at the press of a button). What a person is shown is what Jellyfin lets them
// see: somebody only in titles hidden from them is not here.

import { h, icon, num, debounce, mount } from '../dom.js';
import { api } from '../api.js';
import { replaceQuery } from '../router.js';
import { pageHeader, dataView, sk, emptyState, poster, segmented, setBusy, errorState } from '../components.js';
import { button } from '../../finui/components/button/button.js';
import { mediaCard } from '../../finui/components/media-card/media-card.js';
import { t } from '../i18n.js';

// Each sort in the direction one means by it: names from A, titles from the most.
const SORTS = [{ value: 'name', label: t('pages.people.sort.name'), dir: 'asc' }, { value: 'titles', label: t('pages.people.sort.titles'), dir: 'desc' }];
const CREDIT = { Actor: () => t('pages.people.actors'), Director: () => t('pages.people.directors') };
const filterOf = (query) => {
  const sort = SORTS.find((x) => x.value === query.get('sort')) || SORTS[0];
  return { q: query.get('q') || '', kind: CREDIT[query.get('kind')] ? query.get('kind') : '', sort: sort.value, dir: sort.dir };
};
// Shared with the prefetcher, so a prefetched view has exactly the address the page asks for.
const loadPeople = (f, page, signal) => api.get('/people', { q: f.q, kind: f.kind, sort: f.sort, dir: f.dir, page: page > 1 ? page : '' }, { signal });
export const prefetchPeople = ({ query, signal }) => [() => loadPeople(filterOf(query), 1, signal)];

function personSub(p) {
  const credit = p.is_actor && p.is_director ? t('pages.people.actor_director') : p.is_director ? t('credit.director') : t('credit.actor');
  return `${credit} · ${t('pages.person.titles_in_library', { count: p.titles })}`;
}
const personCard = (p) => h('li', null, mediaCard({ href: `/people/${p.id}`, poster: poster(p.has_image ? p.id : null, p.name, { w: 300, cls: 'fui-poster--grid' }), name: p.name, sub: personSub(p) }));

export default function peoplePage(ctx) {
  const f = filterOf(ctx.query);
  ctx.title(t('nav.people'));
  const view = h('div', { class: 'stack' });
  let observer = null;
  ctx.onCleanup(() => observer && observer.disconnect());

  function apply() {
    replaceQuery({ q: f.q, kind: f.kind, sort: f.sort === 'name' ? '' : f.sort });
    dv.load();
  }

  const search = h('input', { class: 'fui-field__input fui-field__input--search', type: 'search', placeholder: t('pages.people.find'), value: f.q, 'aria-label': t('pages.people.find_aria'), autocomplete: 'off' });
  const onSearch = debounce(() => { f.q = search.value.trim(); apply(); }, 250);
  search.addEventListener('input', onSearch);
  ctx.onCleanup(() => onSearch.cancel());
  const sortPick = h('div', { class: 'titles-sort' }, segmented({ label: t('pages.people.sort_by'), size: 'sm', value: f.sort, options: SORTS,
    onChange: (v) => { const x = SORTS.find((o) => o.value === v); f.sort = x.value; f.dir = x.dir; apply(); } }));
  const kindSlot = h('div', { class: 'titles-kinds' });
  const count = h('p', { class: 'result-count', 'aria-live': 'polite' });

  const dv = dataView({
    container: view, signal: ctx.signal,
    skeleton: () => h('ul', { class: 'fui-media-card__grid titles-grid' }, Array.from({ length: 12 }, () => h('li', null, sk.block(180)))),
    fetch: () => loadPeople(f, 1, ctx.signal),
    render: (d) => {
      if (observer) observer.disconnect();
      count.textContent = t('pages.people.count', { count: d.total });
      mount(kindSlot, d.kinds.length > 1 ? segmented({ label: t('pages.people.kind_label'), size: 'sm', value: f.kind,
        options: [{ value: '', label: t('pages.people.all') }, ...d.kinds.map((x) => ({ value: x.kind, label: `${CREDIT[x.kind] ? CREDIT[x.kind]() : x.kind} (${num(x.count)})` }))],
        onChange: (v) => { f.kind = v; apply(); } }) : null);
      if (!d.items.length) return emptyState(f.q || f.kind ? t('pages.people.no_match_title') : t('pages.people.nobody_title'), f.q || f.kind ? t('pages.people.no_match_sub') : t('pages.people.nobody_sub'));
      const grid = h('ul', { class: 'fui-media-card__grid titles-grid' }, d.items.map(personCard));
      let page = 1, shown = d.items.length, busy = false;
      const more = button({ variant: 'ghost', class: 'titles-more', onClick: () => next() }, t('pages.libraries.show_more'));
      const err = h('div');
      const tail = h('div', { class: 'titles-tail' }, more, err);
      const paintMore = () => { more.hidden = shown >= d.total; more.lastChild.textContent = t('pages.libraries.show_n_more', { count: Math.min(d.page_size, d.total - shown) }); };
      async function next() {
        if (busy || shown >= d.total) return;
        busy = true; setBusy(more, true, t('common.loading')); mount(err);
        try {
          const n = await loadPeople(f, page + 1, ctx.signal);
          page += 1; shown += n.items.length;
          grid.append(...n.items.map(personCard));
          if (!n.items.length) shown = d.total;
        } catch (e) {
          if (!ctx.signal.aborted) mount(err, errorState(e, next));
        } finally { busy = false; setBusy(more, false); paintMore(); }
      }
      paintMore();
      // The end of the grid coming into view asks for the next page; the button is there for a keyboard.
      if ('IntersectionObserver' in window) {
        observer = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting)) next(); }, { rootMargin: '600px 0px' });
        observer.observe(tail);
      }
      return [grid, tail];
    },
  });

  ctx.root.append(pageHeader(t('nav.people'), t('pages.people.sub')),
    h('div', { class: 'filters' }, h('div', { class: 'fui-field__search titles-search' }, icon('search', 14), search), sortPick, kindSlot), count, view);
  dv.load();
}
