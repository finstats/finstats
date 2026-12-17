// /people/:id: one actor or director. What they are in on this server, and how much of it has been watched.

import { Card } from '@/components/ui/card';
import { Chip, ChipSet } from '@/components/ui/chip';
import { EmptyState } from '@/components/ui/empty';
import { Skeleton, SkeletonCard, SkeletonLine, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { FilterBar } from '@/components/filters';
import { Poster } from '@/components/media';
import { type Watcher, WatchersTable } from '@/components/people';
import { RelTime } from '@/components/time';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { compact, duration, durationExact, num } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { during, type Period, periodOf } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import type { PageProps, Prefetch } from '@/lib/router';
import { useRange } from '@/lib/scope';
import { can } from '@/lib/state';
import type { Stamp } from '@/lib/types';

interface Person {
  id: string;
  name: string;
  has_image?: boolean;
  is_actor?: boolean;
  is_director?: boolean;
  /** How many titles in the library they are credited in. */
  titles: number;
}
interface Credit {
  id: string;
  name: string;
  type: string;
  year?: number | null;
  /** What they did in it, 'Actor' or 'Director' or both with a comma between. */
  kinds?: string | null;
  role?: string | null;
  plays: number;
  watch_s: number;
  removed?: boolean;
}
interface PersonAnswer {
  person: Person;
  totals?: { watch_s?: number; plays?: number; titles_watched?: number; last_played_at?: Stamp | null };
  titles?: Credit[];
  watchers?: Watcher[];
}

const loadPerson = (id: string, period: Period, signal: AbortSignal): Promise<PersonAnswer> =>
  api.get(`/people/${encodeURIComponent(id)}`, during(period), { signal });

export const prefetchPerson: Prefetch = ({ params, query, signal }) =>
  [() => loadPerson(params.id!, periodOf(query), signal)];

export function PersonPage({ params, query }: PageProps) {
  const range = useRange(query);
  const view = useData((signal) => loadPerson(params.id!, range.period, signal), [range.period]);
  usePresetsAhead({ settled: !!view.data, shown: range.period }, (days, signal) => loadPerson(params.id!, days, signal));
  useTitle(view.data?.person.name ?? t('pages.person.page_title'));

  return (
    <>
      <FilterBar {...range} />
      <DataView view={view} className="stack" skeleton={<PersonSkeleton />}>
        {({ person, totals = {}, titles = [], watchers }) => {
          const watched = titles.filter((title) => title.plays > 0);
          const unwatched = titles.filter((title) => !title.plays);
          return (
            <>
              <Hero person={person} />
              <Totals person={person} totals={totals} />
              <Card title={t('pages.person.watched')} sub={t('pages.person.watched_sub')}>
                {watched.length > 0 && <Titles titles={watched} withTime />}
                {!watched.length && <EmptyState title={t('pages.person.nothing_played')} />}
              </Card>
              {unwatched.length > 0 && (
                <Card title={t('pages.person.also_in_library')} sub={t('pages.person.not_played')}>
                  <Titles titles={unwatched} />
                </Card>
              )}
              {can('see_everyone') && !!watchers?.length && (
                <Card flush title={t('pages.person.watched_by')}><WatchersTable watchers={watchers} /></Card>
              )}
            </>
          );
        }}
      </DataView>
    </>
  );
}

function Hero({ person }: { person: Person }) {
  return (
    <div className="item-hero">
      <Poster id={person.has_image ? person.id : null} name={person.name} width={300} size="lg" />
      <div className="item-hero-text">
        <h1 className="fui-page-header__title">{person.name}</h1>
        <ChipSet>
          {person.is_actor && <Chip>{t('credit.actor')}</Chip>}
          {person.is_director && <Chip>{t('credit.director')}</Chip>}
          <Chip>{t('pages.person.titles_in_library', { count: person.titles })}</Chip>
        </ChipSet>
      </div>
    </div>
  );
}

function Totals({ person, totals }: { person: Person; totals: NonNullable<PersonAnswer['totals']> }) {
  const { watch_s, plays, titles_watched, last_played_at } = totals;
  return (
    <StatTiles three>
      <StatTile
        label={t('terms.watch_time')}
        value={duration(watch_s)}
        title={durationExact(watch_s)}
        hint={t('pages.person.watch_time_hint')}
      />
      <StatTile
        label={t('pages.person.plays')}
        value={compact(plays)}
        title={num(plays)}
        hint={last_played_at
          ? tNode('pages.person.last_when', { when: <RelTime at={last_played_at} className="" /> })
          : t('pages.person.never_played')}
      />
      <StatTile
        label={t('pages.person.titles_watched')}
        value={t('pages.person.of_total', { seen: titles_watched, total: person.titles })}
      />
    </StatTiles>
  );
}

function Titles({ titles, withTime }: { titles: Credit[]; withTime?: boolean }) {
  return (
    <ul className="fui-media-card__grid">
      {titles.map((title) => <li key={title.id}><TitleCard title={title} withTime={withTime} /></li>)}
    </ul>
  );
}

function TitleCard({ title, withTime }: { title: Credit; withTime?: boolean }) {
  const credit = creditWords(title);
  const about = [typeLabel(title.type), title.year, title.removed && t('pages.person.not_in_library')];
  return (
    <a className="fui-media-card" href={`/items/${title.id}`}>
      <Poster id={title.id} name={title.name} width={300} size="grid" />
      <span className="fui-media-card__name">{title.name}</span>
      <span className="fui-media-card__sub">{about.filter(Boolean).join(' · ')}</span>
      {credit && <span className="fui-media-card__sub">{credit}</span>}
      {withTime && (
        <span className="fui-media-card__sub mono" title={durationExact(title.watch_s)}>
          {`${duration(title.watch_s)} · ${t('terms.play', { count: title.plays })}`}
        </span>
      )}
    </a>
  );
}

const typeLabel = (type: string) => (type === 'Movie' || type === 'Series' ? t(`item_type.${type}`) : type);

/** What they did in a title: "as Nora", "Director". */
function creditWords({ kinds, role }: Credit): string | null {
  const directed = kinds?.includes('Director');
  if (!directed) return role ? t('pages.person.as_role', { role }) : null;
  if (!kinds?.includes('Actor')) return t('credit.director');
  return role ? t('pages.person.director_as', { role }) : t('pages.person.director_actor');
}

function PersonSkeleton() {
  return (
    <>
      <div className="item-hero">
        <Skeleton className="fui-skeleton--poster-lg" />
        <div className="fui-skeleton__lines">
          <SkeletonLine width="40%" height={28} />
          <SkeletonLine width="30%" />
        </div>
      </div>
      <SkeletonTiles three count={3} />
      <SkeletonCard height={320} />
    </>
  );
}
