// /people: everybody credited in the libraries, actors and directors alike: a grid of portraits by name, searched and
// sorted on the server. What a person is shown is what Jellyfin lets them see: somebody only in titles hidden from them
// is not here.

import { useState } from 'react';
import { EmptyState } from '@/components/ui/empty';
import { MediaCard } from '@/components/ui/media-card';
import { PageHeader } from '@/components/ui/page-header';
import { Segmented } from '@/components/ui/segmented';
import { EndlessGrid, EndlessGridSkeleton, type GridPart } from '@/components/endless';
import { Poster } from '@/components/media';
import { SearchField } from '@/components/search-field';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { num } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { type PageProps, type Prefetch, replaceQuery } from '@/lib/router';
import { useKept } from '@/lib/use-kept';

interface Person {
  id: string;
  name: string;
  has_image?: boolean;
  is_actor?: boolean;
  is_director?: boolean;
  /** How many titles they are credited in. */
  titles: number;
}
interface People extends GridPart<Person> { kinds: { kind: string; count: number }[] }

// Each in the direction one means by it: names from A, titles from the most.
const SORTS = [
  { value: 'name', label: t('pages.people.sort.name'), dir: 'asc' },
  { value: 'titles', label: t('pages.people.sort.titles'), dir: 'desc' },
];
const KIND_LABEL: Record<string, string> = { Actor: t('pages.people.actors'), Director: t('pages.people.directors') };

interface Filters { q: string; kind: string; sort: string }

function filtersOf(query: URLSearchParams): Filters {
  const kind = query.get('kind') || '', sort = query.get('sort') || '';
  return {
    q: query.get('q') || '',
    kind: KIND_LABEL[kind] ? kind : '',
    sort: SORTS.some(({ value }) => value === sort) ? sort : 'name',
  };
}

function loadPeople({ q, kind, sort }: Filters, page: number, signal: AbortSignal): Promise<People> {
  const { dir } = SORTS.find(({ value }) => value === sort)!;
  return api.get('/people', { q, kind, sort, dir, page: page > 1 ? page : '' }, { signal });
}

export const prefetchPeople: Prefetch = ({ query, signal }) => [() => loadPeople(filtersOf(query), 1, signal)];

export function PeoplePage({ query }: PageProps) {
  useTitle(t('nav.people'));
  const [filters, setFilters] = useState(() => filtersOf(query));
  const view = useData((signal) => loadPeople(filters, 1, signal), [filters]);
  const people = useKept(view.data);

  const change = (changes: Partial<Filters>) => {
    const next = { ...filters, ...changes };
    replaceQuery({ ...next, sort: next.sort === 'name' ? '' : next.sort });
    setFilters(next);
  };

  return (
    <>
      <PageHeader title={t('nav.people')} sub={t('pages.people.sub')} />
      <div className="filters">
        <SearchField
          className="titles-search"
          value={filters.q}
          placeholder={t('pages.people.find')}
          label={t('pages.people.find_aria')}
          onSearch={(q) => change({ q })}
        />
        <div className="titles-sort">
          <Segmented
            size="sm"
            label={t('pages.people.sort_by')}
            options={SORTS}
            value={filters.sort}
            onChange={(sort) => change({ sort })}
          />
        </div>
        <div className="titles-kinds">
          {people && people.kinds.length > 1 && (
            <KindChoice kinds={people.kinds} value={filters.kind} onChange={(kind) => change({ kind })} />
          )}
        </div>
      </div>
      <p className="result-count" aria-live="polite">{people && t('pages.people.count', { count: people.total })}</p>
      <DataView view={view} className="stack" skeleton={<EndlessGridSkeleton />}>
        {(first) => (first.items.length ? (
          <EndlessGrid first={first} load={(page, signal) => loadPeople(filters, page, signal)}>
            {(person: Person) => <PersonCard person={person} />}
          </EndlessGrid>
        ) : <Nobody filtered={!!(filters.q || filters.kind)} />)}
      </DataView>
    </>
  );
}

interface KindChoiceProps { kinds: People['kinds']; value: string; onChange: (kind: string) => void }

function KindChoice({ kinds, value, onChange }: KindChoiceProps) {
  const options = kinds.map(({ kind, count }) => ({ value: kind, label: `${KIND_LABEL[kind] ?? kind} (${num(count)})` }));
  return (
    <Segmented
      size="sm"
      label={t('pages.people.kind_label')}
      options={[{ value: '', label: t('pages.people.all') }, ...options]}
      value={value}
      onChange={onChange}
    />
  );
}

function PersonCard({ person }: { person: Person }) {
  return (
    <MediaCard
      href={`/people/${person.id}`}
      poster={<Poster id={person.has_image ? person.id : null} name={person.name} width={300} size="grid" />}
      name={person.name}
      sub={`${creditOf(person)} · ${t('pages.person.titles_in_library', { count: person.titles })}`}
    />
  );
}

function creditOf({ is_actor, is_director }: Person): string {
  if (is_actor && is_director) return t('pages.people.actor_director');
  return is_director ? t('credit.director') : t('credit.actor');
}

function Nobody({ filtered }: { filtered: boolean }) {
  if (filtered) {
    return (
      <EmptyState title={t('pages.people.no_match_title')}>
        {t('pages.people.no_match_sub')}
      </EmptyState>
    );
  }
  return <EmptyState title={t('pages.people.nobody_title')}>{t('pages.people.nobody_sub')}</EmptyState>;
}
