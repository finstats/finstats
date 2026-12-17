// /libraries: every library, and what they are made of. /libraries/:id: one of them. Everything in it has a page of its
// own (libraries/titles.tsx).

import type { ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { EmptyChart, EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { MediaCard, MediaGrid } from '@/components/ui/media-card';
import { PageHeader } from '@/components/ui/page-header';
import { Skeleton, SkeletonBlock, SkeletonCard, SkeletonLine, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTiles } from '@/components/ui/stat-tile';
import { ActivityCard } from '@/components/cards';
import { FilterBar } from '@/components/filters';
import { Poster } from '@/components/media';
import { Duration, RelTime } from '@/components/time';
import { TopList } from '@/components/top-list';
import { cn } from '@/finui/cn';
import { api, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { bytes, dateTime, num, relTime } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { during, type Period, periodOf } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import { idPath } from '@/lib/ids';
import type { PageProps, Prefetch } from '@/lib/router';
import { useRange } from '@/lib/scope';
import { can } from '@/lib/state';
import { useKept } from '@/lib/use-kept';
import { KINDS as PROBLEMS } from '@/pages/health';
import {
  contents, kindLabel, type Library, LibraryArt, type LibraryItem, loadLibrary, removedLast,
} from './libraries/library';
import { loadMakeUp, MakeUp, pickedLibraries } from './libraries/make-up';

export { LibraryTitlesPage, prefetchLibraryTitles } from './libraries/titles';

// ---------------------------------------------------------------- /libraries

const loadLibraries = (period: Period, signal: AbortSignal): Promise<{ libraries?: Library[] }> =>
  api.get('/libraries', during(period), { signal });

export const prefetchLibraries: Prefetch = ({ query, signal }) => [
  () => loadLibraries(periodOf(query), signal),
  () => loadMakeUp(pickedLibraries(query), signal),
];

export function LibrariesPage({ query }: PageProps) {
  useTitle(t('nav.libraries'));
  const range = useRange(query);
  const view = useData((signal) => loadLibraries(range.period, signal), [range.period]);
  usePresetsAhead({ settled: !!view.data, shown: range.period }, (days, signal) => loadLibraries(days, signal));

  return (
    <>
      <PageHeader title={t('nav.libraries')} sub={t('pages.libraries.sub')} />
      <FilterBar {...range} />
      <DataView view={view} skeleton={<LibrariesSkeleton />}>
        {({ libraries = [] }) => <LibraryCards libraries={libraries} />}
      </DataView>
      <MakeUp query={query} />
    </>
  );
}

function LibraryCards({ libraries }: { libraries: Library[] }) {
  if (!libraries.length) {
    return (
      <EmptyState title={t('pages.libraries.empty_title')}>
        {t('pages.libraries.empty_sub')}
      </EmptyState>
    );
  }
  // The most watched first; one that left Jellyfin after those still there.
  const order = libraries.toSorted((a, b) => removedLast(a, b) || (b.watch_s || 0) - (a.watch_s || 0));
  return (
    <div className="lib-grid">
      {order.map((library) => <LibraryCard key={library.id} library={library} />)}
    </div>
  );
}

const KIND_ICON: Record<string, 'film' | 'play' | 'activity'> = { movies: 'film', tvshows: 'play', music: 'activity' };

function LibraryCard({ library }: { library: Library }) {
  const { id, name, removed, plays, watch_s, last_played_at } = library;
  const icon = (
    <span className="lib-icon">
      <Icon name={KIND_ICON[library.collection_type ?? ''] ?? 'library'} size={16} />
    </span>
  );
  return (
    <a className={cn('lib-card', removed && 'is-dim')} href={`/libraries/${id}`}>
      <div className="lib-head">
        <LibraryArt library={library} width={300} className="lib-art" fallback={icon} />
        <div>
          <div className="lib-name">{name}</div>
          <div className="lib-kind">{listed(kindLabel(library), library.removed && t('pages.libraries.removed'))}</div>
        </div>
      </div>
      <div className="lib-counts mono">{listed(contents(library), sizeOf(library))}</div>
      <dl className="lib-stats">
        <div><dt>{t('terms.watch_time')}</dt><dd><Duration seconds={watch_s} /></dd></div>
        <div><dt>{t('pages.libraries.plays')}</dt><dd className="mono">{num(plays)}</dd></div>
        <div>
          <dt>{t('pages.libraries.last_played')}</dt>
          <dd className="mono" title={last_played_at ? dateTime(last_played_at) : ''}>
            {last_played_at ? relTime(last_played_at) : t('pages.libraries.never')}
          </dd>
        </div>
      </dl>
    </a>
  );
}

const sizeOf = ({ size_bytes }: Library) => !!size_bytes && bytes(size_bytes);
const listed = (...words: (string | false | undefined)[]) => words.filter(Boolean).join(' · ');

function LibrariesSkeleton() {
  return (
    <div className="lib-grid">
      {[0, 1, 2].map((i) => (
        <div key={i} className="lib-card">
          <SkeletonLine width="40%" height={16} />
          <SkeletonLine width="60%" />
          <SkeletonBlock height={48} />
        </div>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------- /libraries/:id

interface Health { total: number; kinds: { kind: string; count: number }[] }

const loadHealth = (id: string, signal: AbortSignal): Promise<Health | null> =>
  soft(api.get('/library/health', { library_id: id }, { signal }));

export const prefetchLibrary: Prefetch = ({ params, query, signal }) => {
  const id = params.id!;
  const jobs: ReturnType<Prefetch> = [
    () => loadLibrary(id, periodOf(query), signal),
    () => loadMakeUp(pickedLibraries(query, id), signal),
  ];
  if (can('see_server')) jobs.push(() => loadHealth(id, signal));
  return jobs;
};

export function LibraryPage({ params, query }: PageProps) {
  const id = params.id!;
  const range = useRange(query);
  const view = useData((signal) => loadLibrary(id, range.period, signal), [range.period]);
  usePresetsAhead({ settled: !!view.data, shown: range.period }, (days, signal) => loadLibrary(id, days, signal));
  const library = useKept(view.data?.library);
  useTitle(library?.name ?? t('pages.libraries.library'));

  const everything = (
    <Button href={`/libraries/${idPath(id)}/titles`} size="sm" variant="ghost">
      {t('pages.libraries.everything_in_it')}
      <Icon name="chevronRight" size={13} />
    </Button>
  );
  return (
    <>
      <a className="back-link" href="/libraries">
        <Icon name="chevronLeft" size={14} />
        {t('nav.libraries')}
      </a>
      <div><LibraryHeader library={library} failed={!!view.error} /></div>
      <FilterBar {...range} />
      <DataView view={view} className="stack" skeleton={<LibrarySkeleton />}>
        {(data) => (
          <>
            <LibraryTotals library={data.library} />
            <ActivityCard daily={data.daily} bucket={data.bucket} />
            <Card title={t('pages.libraries.most_watched')} sub={t('pages.libraries.by_watch_time')}>
              <TopList rows={data.top} />
            </Card>
            <Card title={t('pages.libraries.recently_added')} actions={everything}>
              <RecentlyAdded items={data.recently_added} />
            </Card>
          </>
        )}
      </DataView>
      {can('see_server') && <HealthCard id={id} />}
      <MakeUp query={query} own={id} />
    </>
  );
}

function LibraryHeader({ library, failed }: { library: Library | undefined; failed: boolean }) {
  if (!library && failed) return <PageHeader className="lib-page-header" title={t('pages.libraries.library')} />;
  if (!library) {
    return (
      <PageHeader
        className="lib-page-header"
        title={<SkeletonLine width="200px" height={22} />}
        sub={<SkeletonLine width="260px" height={10} />}
        right={<Skeleton className="lib-art lib-art-lg" />}
      />
    );
  }
  return (
    <PageHeader
      className="lib-page-header"
      title={library.name}
      sub={listed(
        kindLabel(library),
        contents(library),
        sizeOf(library),
        library.removed && t('pages.libraries.removed'),
      )}
      right={!library.removed && <LibraryArt library={library} width={480} className="lib-art lib-art-lg" />}
    />
  );
}

function LibraryTotals({ library: { watch_s, plays, last_played_at } }: { library: Library }) {
  return (
    <StatTiles three>
      <Total label={t('terms.watch_time')}><Duration seconds={watch_s} className="" /></Total>
      <Total label={t('pages.libraries.plays')}>{num(plays)}</Total>
      <Total label={t('pages.libraries.last_played')}>
        {last_played_at ? <RelTime at={last_played_at} className="" /> : t('pages.libraries.never')}
      </Total>
    </StatTiles>
  );
}

/** A tile without the line under its figure. */
function Total({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="fui-stat-tile">
      <div className="fui-stat-tile__label">{label}</div>
      <div className="fui-stat-tile__value">{children}</div>
    </div>
  );
}

function RecentlyAdded({ items }: { items: LibraryItem[] | undefined }) {
  if (!items?.length) return <EmptyChart small>{t('pages.libraries.nothing_added')}</EmptyChart>;
  return (
    <MediaGrid>
      {items.map((item) => (
        <MediaCard
          key={item.id}
          href={`/items/${item.id}`}
          poster={<Poster id={item.image_item_id || item.id} name={item.name} width={300} size="grid" />}
          name={item.name}
          sub={[
            item.sub || item.year,
            item.date_created && t('pages.libraries.added', { when: relTime(item.date_created) }),
          ].filter(Boolean).join(' · ')}
        />
      ))}
    </MediaGrid>
  );
}

/** "7 things to look at": this library's share of Library health, and the way to it. */
function HealthCard({ id }: { id: string }) {
  const { data } = useData((signal) => loadHealth(id, signal));
  if (!data?.total) return null;
  const things = (
    <a href={`/server/health?library_id=${encodeURIComponent(id)}`}>
      {t('pages.libraries.things_to_look_at', { count: data.total })}
    </a>
  );
  const kinds = data.kinds
    .filter(({ count }) => count)
    .map(({ kind, count }) => `${num(count)} ${(PROBLEMS[kind]?.[0] ?? kind).toLowerCase()}`);
  return (
    <Card className="health-card" title={t('pages.libraries.health')}>
      <p>{tNode('pages.libraries.health_line', { things, kinds: kinds.join(', ') })}</p>
    </Card>
  );
}

function LibrarySkeleton() {
  return (
    <>
      <SkeletonTiles three count={3} hint={false} />
      <SkeletonCard height={260} />
      <SkeletonCard rows={5} />
    </>
  );
}
