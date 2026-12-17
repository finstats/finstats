// The first page: what is playing now, then the figures of a period, of everybody or of some.

import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import {
  ActivityCard, FailedLoginsCard, GenresCard, GroupsCard, HeatmapCard, InsightTiles, OverviewTiles,
} from '@/components/cards';
import { FilterBar } from '@/components/filters';
import { NowPlayingSection } from '@/components/now-playing';
import { openPlayModal } from '@/components/play-modal';
import { PlaysTable } from '@/components/plays-table';
import { TopList } from '@/components/top-list';
import { api, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { during } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import type { PageProps, Prefetch } from '@/lib/router';
import { type Scope, scopeOf, useScope } from '@/lib/scope';
import { can, me, state } from '@/lib/state';
import { RecapBanner } from '@/pages/recap';
import { ComingUp, DownloadingNow, loadArrivals, loadComing, RecentlyAdded, useDownloads } from './dashboard/cards';

type Stats = Awaited<ReturnType<typeof loadStats>>;

/** Everything the filters narrow. The answer carries the scope it is of: while another is on its way, what is on screen
 *  is still of the one before. */
async function loadStats({ period, userId }: Scope, signal: AbortSignal) {
  const get = (path: string, more = {}) => api.get(path, { ...during(period), user_id: userId, ...more }, { signal });
  const top = (kind: string) => get('/stats/top', { kind, limit: 5 });
  const ranksPeople = can('see_everyone') && !userId;   // one person among one is no ranking, so music takes its place

  const [overview, series, movies, third, heat, recent, insights, groups] = await Promise.all([
    get('/stats/overview'),
    top('series'),
    top('movies'),
    top(ranksPeople ? 'users' : 'music'),
    get('/stats/heatmap'),
    get('/activity', { page: 1, per_page: 8 }),
    soft(get('/stats/insights')),   // the page works without these two
    soft(get('/stats/groups')),
  ]);
  return { period, userId, ranksPeople, overview, series, movies, third, heat, recent, insights, groups };
}

export const prefetchDashboard: Prefetch = ({ query, signal }) => [
  () => loadStats(scopeOf(query), signal),
  () => loadArrivals(signal),
  () => loadComing(signal),
];

export function DashboardPage({ query }: PageProps) {
  useTitle(t('nav.dashboard'));
  const scope = useScope(query);
  const stats = useData((signal) => loadStats(scope, signal), [scope.period, scope.userId]);
  usePresetsAhead(
    { settled: !!stats.data, shown: scope.period, of: scope.userId },
    (days, signal) => loadStats({ ...scope, period: days }, signal),
  );
  // About the library and the calendar, not about plays: no filter applies, so they load once, on their own.
  const arrivals = useData(loadArrivals);
  const coming = useData(loadComing);
  const downloads = useDownloads();
  const server = state.status?.server_name;

  return (
    <>
      <PageHeader
        title={t('nav.dashboard')}
        sub={server ? t('pages.dashboard.sub', { server }) : t('pages.dashboard.sub_default')}
      />
      <RecapBanner />
      <NowPlayingSection />
      <FilterBar {...scope} />
      <DataView view={stats} className="stack" skeleton={<StatsSkeleton />}>
        {(data) => {
          const neverPlayed = data.period === 0 && !data.userId && !data.overview.totals?.plays;
          return (
            <>
              {neverPlayed ? <NothingYet /> : <Figures stats={data} />}
              <DownloadingNow downloads={downloads} />
              <RecentlyAdded arrivals={arrivals.data} />
              <ComingUp entries={coming.data?.entries} />
              {!neverPlayed && <Statistics stats={data} onDeleted={stats.reload} />}
            </>
          );
        }}
      </DataView>
    </>
  );
}

function Figures({ stats: { period, userId, overview, insights } }: { stats: Stats }) {
  const { totals, previous, daily } = overview;
  return (
    <>
      <OverviewTiles
        totals={totals}
        previous={previous}
        daily={daily}
        period={period}
        scoped={!can('see_everyone') || !!userId}
      />
      <InsightTiles insights={insights} />
    </>
  );
}

function Statistics({ stats, onDeleted }: { stats: Stats; onDeleted: () => void }) {
  const { userId, overview, heat, recent, insights, groups } = stats;
  const allPlays = (
    <Button variant="ghost" size="sm" href="/activity">
      {t('pages.dashboard.view_all')}
      <Icon name="chevronRight" size={14} />
    </Button>
  );

  return (
    <>
      <ActivityCard daily={overview.daily} bucket={overview.bucket} />
      <MostWatched stats={stats} />
      {insights ? (
        <div className="grid-heat">
          <HeatmapCard data={heat} />
          <GenresCard genres={insights.genres} />
        </div>
      ) : <HeatmapCard data={heat} />}
      <GroupsCard groups={groups} forUser={whoseCompany(userId)} />
      <FailedLoginsCard logins={insights?.failed_logins} />
      <Card flush title={t('pages.dashboard.recent_activity')} actions={allPlays}>
        <PlaysTable
          plays={recent.rows}
          showUser={can('see_everyone')}
          empty={t('plays_table.empty_range')}
          onOpen={(play) => openPlayModal(play, { onDeleted })}
        />
      </Card>
    </>
  );
}

function MostWatched({ stats: { ranksPeople, series, movies, third } }: { stats: Stats }) {
  const sub = t('widgets.by_watch_time');
  return (
    <div className="grid-3">
      <Card title={t('pages.dashboard.top.series')} sub={sub}><TopList rows={series.rows} /></Card>
      <Card title={t('pages.dashboard.top.movies')} sub={sub}><TopList rows={movies.rows} /></Card>
      {ranksPeople ? (
        <Card title={t('pages.dashboard.top.users')} sub={sub}><TopList rows={third.rows} kind="users" /></Card>
      ) : (
        <Card title={t('pages.dashboard.top.music')} sub={sub}>
          <TopList rows={third.rows} empty={t('pages.dashboard.top.no_music')} />
        </Card>
      )}
    </div>
  );
}

/** Whose companions the groups are of: the one person picked, or whoever may see only themselves. Several (`a,b`) are a
 *  group, not somebody to be with. */
function whoseCompany(userId: string): string | null {
  if (userId && !userId.includes(',')) return userId;
  return can('see_everyone') ? null : me().id;
}

/** A server nobody has played anything on. */
function NothingYet() {
  if (!can('manage')) {
    return (
      <EmptyState title={t('pages.dashboard.empty.title')}>
        {t('pages.dashboard.empty.viewer')}
      </EmptyState>
    );
  }
  const ways = (
    <div className="fui-empty__buttons">
      <Button variant="primary" href="/settings/import#import-jellystat">
        <Icon name="upload" size={14} />
        {t('pages.dashboard.empty.import_jellystat')}
      </Button>
      <Button href="/settings/import#import-streamystats">
        <Icon name="upload" size={14} />
        {t('pages.dashboard.empty.import_streamystats')}
      </Button>
    </div>
  );
  return (
    <EmptyState title={t('pages.dashboard.empty.title')} action={ways}>
      {t('pages.dashboard.empty.manager')}
    </EmptyState>
  );
}

function StatsSkeleton() {
  return (
    <>
      <SkeletonTiles />
      <SkeletonCard height={260} />
      <div className="grid-3">
        <SkeletonCard rows={5} />
        <SkeletonCard rows={5} />
        <SkeletonCard rows={5} />
      </div>
    </>
  );
}
