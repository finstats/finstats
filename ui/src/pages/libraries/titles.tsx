// /libraries/:id/titles: everything a library holds, not only what arrived lately: a grid of posters by name, searched
// and sorted on the server.

import { useState } from 'react';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { MediaCard } from '@/components/ui/media-card';
import { PageHeader } from '@/components/ui/page-header';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonLine } from '@/components/ui/skeleton';
import { EndlessGrid, EndlessGridSkeleton, type GridPart } from '@/components/endless';
import { Poster } from '@/components/media';
import { SearchField } from '@/components/search-field';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { duration, num } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { idPath } from '@/lib/ids';
import { type PageProps, type Prefetch, replaceQuery } from '@/lib/router';
import { periodOf } from '@/lib/period';
import { useKept } from '@/lib/use-kept';
import { loadLibrary } from './library';

interface Title {
  id: string;
  name: string;
  type: string;
  year?: number | null;
  runtime_s?: number | null;
  episodes?: number | null;
  album_artist?: string | null;
  image_item_id?: string | null;
  has_image?: boolean;
}
interface Titles extends GridPart<Title> { types: { type: string; count: number }[] }

// Each in the direction one means by it: names from A, the rest from the most.
const SORTS = [
  { value: 'name', label: t('pages.libraries.sort.name'), dir: 'asc' },
  { value: 'year', label: t('pages.libraries.sort.year'), dir: 'desc' },
  { value: 'added', label: t('pages.libraries.sort.added'), dir: 'desc' },
  { value: 'size', label: t('pages.libraries.sort.size'), dir: 'desc' },
];

interface Filters { q: string; type: string; sort: string }

function filtersOf(query: URLSearchParams): Filters {
  const sort = query.get('sort') || '';
  return {
    q: query.get('q') || '',
    type: query.get('type') || '',
    sort: SORTS.some(({ value }) => value === sort) ? sort : 'name',
  };
}

function loadTitles(id: string, { q, type, sort }: Filters, page: number, signal: AbortSignal): Promise<Titles> {
  const { dir } = SORTS.find(({ value }) => value === sort)!;
  const filters = { q, type, sort, dir, page: page > 1 ? page : '' };
  return api.get(`/libraries/${encodeURIComponent(id)}/titles`, filters, { signal });
}

export const prefetchLibraryTitles: Prefetch = ({ params, query, signal }) => [
  () => loadLibrary(params.id!, periodOf(query), signal),
  () => loadTitles(params.id!, filtersOf(query), 1, signal),
];

export function LibraryTitlesPage({ params, query }: PageProps) {
  const id = params.id!;
  const [filters, setFilters] = useState(() => filtersOf(query));
  const library = useData((signal) => loadLibrary(id, periodOf(query), signal));
  const titles = useData(async (signal) => {
    const first = await loadTitles(id, filters, 1, signal);
    // A library that is not there has no titles either, and says so only when asked for by itself.
    if (!first.items.length) await loadLibrary(id, periodOf(query), signal);
    return first;
  }, [filters]);
  const shown = useKept(titles.data);
  const name = library.data?.library.name;
  useTitle(name ? t('pages.libraries.everything_in', { name }) : t('pages.libraries.library'));

  const change = (changes: Partial<Filters>) => {
    const next = { ...filters, ...changes };
    replaceQuery({ ...next, sort: next.sort === 'name' ? '' : next.sort });
    setFilters(next);
  };

  return (
    <>
      <a className="back-link" href={`/libraries/${idPath(id)}`}>
        <Icon name="chevronLeft" size={14} />
        {name ?? t('pages.libraries.library')}
      </a>
      <div>
        {library.error ? <PageHeader title={t('pages.libraries.library')} /> : (
          <PageHeader
            title={name ?? <SkeletonLine width="200px" height={22} />}
            sub={t('pages.libraries.everything_in_it')}
          />
        )}
      </div>
      <div className="filters">
        <SearchField
          className="titles-search"
          value={filters.q}
          placeholder={t('pages.libraries.find_title')}
          label={t('pages.libraries.find_title_aria')}
          onSearch={(q) => change({ q })}
        />
        <div className="titles-sort">
          <Segmented
            size="sm"
            label={t('pages.libraries.sort_by')}
            options={SORTS}
            value={filters.sort}
            onChange={(sort) => change({ sort })}
          />
        </div>
        <div className="titles-kinds">
          {shown && shown.types.length > 1 && (
            <KindChoice types={shown.types} value={filters.type} onChange={(type) => change({ type })} />
          )}
        </div>
      </div>
      <p className="result-count" aria-live="polite">{shown && t('terms.title', { count: shown.total })}</p>
      <DataView view={titles} className="stack" skeleton={<EndlessGridSkeleton />}>
        {(first) => (first.items.length ? (
          <EndlessGrid first={first} load={(page, signal) => loadTitles(id, filters, page, signal)}>
            {(title: Title) => <TitleCard title={title} />}
          </EndlessGrid>
        ) : <NoTitles filtered={!!(filters.q || filters.type)} />)}
      </DataView>
    </>
  );
}

const TITLE_KINDS = ['Movie', 'Series', 'MusicAlbum', 'MusicVideo', 'Video', 'Book', 'AudioBook'];
const kindLabel = (type: string) => (TITLE_KINDS.includes(type) ? t(`pages.libraries.title_kind.${type}`) : type);

interface KindChoiceProps { types: Titles['types']; value: string; onChange: (type: string) => void }

function KindChoice({ types, value, onChange }: KindChoiceProps) {
  const options = types.map(({ type, count }) => ({ value: type, label: `${kindLabel(type)} (${num(count)})` }));
  return (
    <Segmented
      size="sm"
      label={t('pages.libraries.kind_label')}
      options={[{ value: '', label: t('pages.libraries.all') }, ...options]}
      value={value}
      onChange={onChange}
    />
  );
}

function TitleCard({ title }: { title: Title }) {
  return (
    <MediaCard
      href={`/items/${title.id}`}
      poster={<Poster id={title.has_image ? title.image_item_id : null} name={title.name} width={300} size="grid" />}
      name={title.name}
      sub={aboutTitle(title).filter(Boolean).join(' · ')}
    />
  );
}

function aboutTitle({ type, year, episodes, album_artist, runtime_s }: Title) {
  if (type === 'Series') return [year, episodes != null && t('terms.episode', { count: episodes })];
  if (type === 'MusicAlbum') return [album_artist, year];
  return [year, runtime_s && duration(runtime_s)];
}

function NoTitles({ filtered }: { filtered: boolean }) {
  if (filtered) {
    return (
      <EmptyState title={t('pages.libraries.no_match_title')}>
        {t('pages.libraries.no_match_sub')}
      </EmptyState>
    );
  }
  return (
    <EmptyState title={t('pages.libraries.nothing_here_title')}>
      {t('pages.libraries.nothing_here_sub')}
    </EmptyState>
  );
}
