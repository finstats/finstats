// /items/:id: one title. A film, an episode, a whole show, an album: what it is, who watched it, and how far they came.

import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Skeleton, SkeletonCard, SkeletonLine, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { ActivityCard } from '@/components/cards';
import { FilterBar } from '@/components/filters';
import { openPlayModal } from '@/components/play-modal';
import { PlaysTable } from '@/components/plays-table';
import { RelTime } from '@/components/time';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { compact, duration, durationExact, num } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { during, inLink, type Period, periodOf } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import type { PageProps, Prefetch } from '@/lib/router';
import { useRange } from '@/lib/scope';
import { can } from '@/lib/state';
import type { Play } from '@/lib/types';
import { CastCard, ComingCard, FileCard, MarkedPlayedCard, WatchedByCard } from './item/cards';
import { Hero } from './item/hero';
import { LanguagesCard } from './item/languages';
import type { ItemDetail } from './item/item';
import { SeasonsCard, WhereTheyStop, WhoKeepsWatching } from './item/watching';

/** A show's plays are its episodes'. */
const activityFilter = ({ item }: ItemDetail) => (item.type === 'Series' ? 'series_id' : 'item_id');

async function loadItem(id: string, period: Period, signal: AbortSignal) {
  const detail: ItemDetail = await api.get(`/items/${encodeURIComponent(id)}`, during(period), { signal });
  const latest = { ...during(period), [activityFilter(detail)]: id, page: 1, per_page: 10 };
  const recent: { rows: Play[] } = await api.get('/activity', latest, { signal });
  return { detail, recent };
}

export const prefetchItem: Prefetch = ({ params, query, signal }) =>
  [() => loadItem(params.id!, periodOf(query), signal)];

export function ItemPage({ params, query }: PageProps) {
  const id = params.id!;
  const range = useRange(query);
  const view = useData((signal) => loadItem(id, range.period, signal), [range.period]);
  usePresetsAhead({ settled: !!view.data, shown: range.period }, (days, signal) => loadItem(id, days, signal));
  useTitle(view.data?.detail.item.name ?? t('pages.item.page_title'));

  return (
    <>
      <FilterBar {...range} />
      <DataView view={view} className="stack" skeleton={<ItemSkeleton />}>
        {({ detail, recent }) => {
          const { item, seasons } = detail;
          const plays = `/activity?${activityFilter(detail)}=${encodeURIComponent(id)}&${inLink(range.period)}`;
          return (
            <>
              <Hero item={item} />
              <Totals totals={detail.totals} />
              <ActivityCard daily={detail.daily} bucket={detail.bucket} title={t('pages.item.plays_over_time')} />
              <WhereTheyStop insights={detail.insights} />
              {item.type === 'Series' && <WhoKeepsWatching seasons={seasons} />}
              <CastCard people={detail.people} />
              <ComingCard item={item} />
              <LanguagesCard item={item} />
              <SeasonsCard seasons={seasons} />
              <WatchedByCard watchers={detail.watchers} />
              <MarkedPlayedCard people={detail.played_by} />
              <Card
                flush
                title={t('pages.item.recent_plays')}
                actions={<Button variant="ghost" size="sm" href={plays}>{t('pages.item.view_all')}</Button>}
              >
                <PlaysTable
                  plays={recent.rows}
                  showUser={can('see_everyone')}
                  empty={t('plays_table.empty_range')}
                  onOpen={(play) => openPlayModal(play, { onDeleted: view.reload })}
                />
              </Card>
              <FileCard item={item} />
            </>
          );
        }}
      </DataView>
    </>
  );
}

function Totals({ totals = {} }: Pick<ItemDetail, 'totals'>) {
  const { watch_s, plays, users, last_played_at } = totals;
  return (
    <StatTiles three>
      <StatTile label={t('terms.watch_time')} value={duration(watch_s)} title={durationExact(watch_s)} />
      <StatTile
        label={t('pages.item.plays')}
        value={compact(plays)}
        title={num(plays)}
        hint={last_played_at
          ? tNode('pages.item.last_when', { when: <RelTime at={last_played_at} className="" /> })
          : t('pages.item.never_played')}
      />
      <StatTile label={t('pages.item.watched_by')} value={t('terms.user', { count: users })} />
    </StatTiles>
  );
}

function ItemSkeleton() {
  return (
    <>
      <div className="item-hero">
        <Skeleton className="fui-skeleton--poster-lg" />
        <div className="fui-skeleton__lines">
          <SkeletonLine width="40%" height={28} />
          <SkeletonLine width="60%" />
          <SkeletonLine width="30%" />
        </div>
      </div>
      <SkeletonTiles three count={3} />
      <SkeletonCard height={240} />
    </>
  );
}
