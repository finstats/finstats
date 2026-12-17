// /users: everybody, by how much they watch. /users/:id: one person, and what they have been watching.

import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Chip } from '@/components/ui/chip';
import { DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonCard, SkeletonRows, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { ActivityCard, GenresCard, GroupsCard, HeatmapCard } from '@/components/cards';
import { BucketList, MethodsBar } from '@/components/charts';
import { FilterBar } from '@/components/filters';
import { Avatar, PersonHeader } from '@/components/media';
import { Nothing } from '@/components/nothing';
import { openPlayModal } from '@/components/play-modal';
import { PlaysTable } from '@/components/plays-table';
import { Duration, RelTime } from '@/components/time';
import { TopList } from '@/components/top-list';
import { Agenda, loadUpcoming, type UpcomingEntry } from '@/components/upcoming';
import { hasWatchlist } from '@/components/watchlist';
import { api, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { compact, duration, durationExact, num } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { during, inLink, type Period, periodOf } from '@/lib/period';
import { usePresetsAhead } from '@/lib/presets-ahead';
import type { PageProps, Prefetch } from '@/lib/router';
import { useRange } from '@/lib/scope';
import { can, isAdmin, me, state } from '@/lib/state';
import type { Bucket, DailyRow, Groups, HeatmapData, Play, Stamp, TopRow } from '@/lib/types';
import { useKept } from '@/lib/use-kept';
import { ShowsCard, StreaksRow, useShowProgress } from './showprogress';
import {
  AddressesTable, DevicesTable, type JellyfinFlags, JellyfinStrip, type UserAddress, type UserDevice,
} from './users/details';

interface User {
  id: string;
  name: string;
  has_image?: boolean;
  is_admin?: boolean;
  is_disabled?: boolean;
  /** Jellyfin no longer has them; their history stays. */
  removed?: boolean;
  last_activity_at?: Stamp | null;
}

// ---------------------------------------------------------------- /users

interface UserRow extends User {
  plays: number;
  watch_s: number;
  last_played_at?: Stamp | null;
  last_item_name?: string | null;
  last_client?: string | null;
}

const loadUsers = (period: Period, signal: AbortSignal): Promise<{ users?: UserRow[] }> =>
  api.get('/users', during(period), { signal });

export const prefetchUsers: Prefetch = ({ query, signal }) => [() => loadUsers(periodOf(query), signal)];

export function UsersPage({ query }: PageProps) {
  useTitle(t('nav.users'));
  const range = useRange(query);
  const view = useData((signal) => loadUsers(range.period, signal), [range.period]);
  usePresetsAhead({ settled: !!view.data, shown: range.period }, (days, signal) => loadUsers(days, signal));

  return (
    <>
      <PageHeader title={t('nav.users')} sub={t('pages.users.sub')} />
      <FilterBar {...range} />
      <Card flush>
        <DataView view={view} skeleton={<SkeletonRows />}>
          {({ users = [] }) => <UsersTable users={users.toSorted((a, b) => (b.watch_s || 0) - (a.watch_s || 0))} />}
        </DataView>
      </Card>
    </>
  );
}

function UsersTable({ users }: { users: UserRow[] }) {
  return (
    <DataTable
      hover
      rows={users}
      rowKey={(user) => user.id}
      rowProps={(user) => ({ className: user.removed || user.is_disabled ? 'is-dim' : undefined })}
      empty={<EmptyState title={t('pages.users.empty_title')}>{t('pages.users.empty_sub')}</EmptyState>}
      columns={[
        { key: 'user', header: t('plays_table.user'), cell: (user) => <UserName user={user} /> },
        {
          key: 'plays',
          header: t('pages.users.plays'),
          align: 'right',
          className: 'mono',
          cell: (user) => num(user.plays),
        },
        {
          key: 'watch',
          header: t('terms.watch_time'),
          align: 'right',
          cell: (user) => <Duration seconds={user.watch_s} />,
        },
        {
          key: 'last_played',
          header: t('pages.users.last_played'),
          cell: ({ last_played_at: at }) =>
            (at ? <RelTime at={at} /> : <span className="muted">{t('pages.users.never')}</span>),
        },
        {
          key: 'last_title',
          header: t('pages.users.last_title'),
          className: 'trunc-cell',
          cell: (user) => user.last_item_name || <Nothing />,
        },
        { key: 'last_client', header: t('pages.users.last_client'), cell: (user) => user.last_client || <Nothing /> },
        {
          key: 'last_seen',
          header: t('pages.users.last_seen_jellyfin'),
          cell: ({ last_activity_at: at }) => (at ? <RelTime at={at} /> : <Nothing />),
        },
      ]}
    />
  );
}

function UserName({ user }: { user: UserRow }) {
  return (
    <a className="user-cell user-cell-lg" href={`/users/${user.id}`}>
      <Avatar id={user.id} name={user.name} size={30} hasImage={user.has_image} />
      <span className="user-ident">
        <span className="user-name">{user.name}</span>
        <span className="user-tags">
          {user.is_admin && <Chip>{t('pages.users.admin')}</Chip>}
          {user.is_disabled && <Chip>{t('pages.users.disabled')}</Chip>}
          {user.removed && <Chip>{t('pages.users.removed_chip')}</Chip>}
        </span>
      </span>
    </a>
  );
}

// ---------------------------------------------------------------- /users/:id

interface UserDetail {
  user: User;
  totals?: {
    watch_s?: number;
    plays?: number;
    distinct_items?: number;
    movies?: number;
    episodes?: number;
    tracks?: number;
  };
  jellyfin?: JellyfinFlags | null;
  daily?: DailyRow[];
  bucket?: string;
  heatmap?: HeatmapData;
  top_series?: TopRow[];
  top_movies?: TopRow[];
  methods?: Bucket[];
  clients?: Bucket[];
  genres?: Bucket[];
  devices?: UserDevice[];
  ips?: UserAddress[];
}
interface UserAnswer { detail: UserDetail; recent: { rows: Play[] }; groups: Groups | null }

async function loadUser(id: string, period: Period, signal: AbortSignal): Promise<UserAnswer> {
  const [detail, recent, groups] = await Promise.all([
    api.get(`/users/${encodeURIComponent(id)}`, during(period), { signal }),
    api.get('/activity', { ...during(period), user_id: id, page: 1, per_page: 10 }, { signal }),
    soft(api.get('/stats/groups', { ...during(period), user_id: id }, { signal })),
  ]);
  return { detail, recent, groups };
}

/** What is coming for the shows this person watches. Nothing is asked when no Sonarr is connected. */
const loadComing = async (id: string, signal: AbortSignal) =>
  (state.user?.features?.upcoming ? soft(loadUpcoming({ days: 30, userId: id, mine: true }, signal)) : null);

export const prefetchUser: Prefetch = ({ params, query, signal }) => [
  () => loadUser(params.id!, periodOf(query), signal),
  () => loadComing(params.id!, signal),
];

export function UserPage({ params, query }: PageProps) {
  const id = params.id!;
  const range = useRange(query);
  const view = useData((signal) => loadUser(id, range.period, signal), [range.period]);
  usePresetsAhead({ settled: !!view.data, shown: range.period }, (days, signal) => loadUser(id, days, signal));
  // These two are of all time and of the days ahead, whatever the range, so they load once, on their own.
  const progress = useShowProgress(id);
  const coming = useData((signal) => loadComing(id, signal));
  const user = useKept(view.data?.detail.user);
  useTitle(user?.name ?? t('pages.users.page_title'));

  return (
    <>
      <div>
        {!user && view.error ? <PageHeader title={t('plays_table.user')} /> : (
          <PersonHeader
            person={user ?? { id }}
            sub={user && <UserStanding user={user} />}
            action={<RecapLink id={id} />}
          />
        )}
      </div>
      <UserTabs id={id} current="overview" />
      <StreaksRow view={progress} />
      <FilterBar {...range} />
      <DataView view={view} className="stack" skeleton={<UserSkeleton />}>
        {({ detail, recent, groups }) => (
          <>
            <UserTotals totals={detail.totals} />
            <JellyfinStrip flags={detail.jellyfin} />
            <ActivityCard daily={detail.daily} bucket={detail.bucket} />
            <Habits detail={detail} />
            <ShowsCard view={progress} />
            <ComingUpCard id={id} entries={coming.data?.entries} />
            {detail.genres && <GenresCard genres={detail.genres} />}
            <GroupsCard groups={groups} forUser={id} />
            <Card flush title={t('pages.users.devices')}><DevicesTable devices={detail.devices} /></Card>
            {can('see_network') && (
              <Card flush title={t('pages.users.ip_addresses')} sub={t('pages.users.ip_addresses_sub')}>
                <AddressesTable addresses={detail.ips} />
              </Card>
            )}
            <RecentPlays id={id} period={range.period} plays={recent.rows} onDeleted={view.reload} />
          </>
        )}
      </DataView>
    </>
  );
}

/** Overview, Timeline and Watchlist, under a person's header. Links, so each view has its own address. A watchlist is only
 *  ever one's own, so only one's own profile has the tab. */
export function UserTabs({ id, current }: { id: string; current: 'overview' | 'timeline' | 'watchlist' }) {
  const tabs = [
    { key: 'overview', label: t('pages.users.tab_overview'), href: `/users/${id}` },
    { key: 'timeline', label: t('pages.users.tab_timeline'), href: `/users/${id}/timeline` },
  ];
  if (hasWatchlist() && id === me().id) {
    tabs.push({ key: 'watchlist', label: t('terms.watchlist'), href: `/users/${id}/watchlist` });
  }
  return (
    <nav className="fui-segmented entity-tabs" aria-label={t('pages.users.tabs_label')}>
      {tabs.map(({ key, label, href }) => (
        <a key={key} className="fui-segmented__option" href={href} aria-current={key === current ? 'page' : undefined}>
          {label}
        </a>
      ))}
    </nav>
  );
}

/** Their year, for an administrator looking at somebody else. */
function RecapLink({ id }: { id: string }) {
  if (!isAdmin() || id === me().id) return null;
  return (
    <Button variant="ghost" size="sm" className="entity-action" href={`/recap?user=${encodeURIComponent(id)}`}>
      <Icon name="recap" size={14} />
      {t('pages.users.open_recap')}
    </Button>
  );
}

/** "Administrator · disabled · last seen 3 hours ago". */
function UserStanding({ user }: { user: User }) {
  const standing = [
    user.is_admin ? t('nav.role_admin') : t('pages.users.role_user'),
    user.is_disabled && t('pages.users.disabled_lower'),
    user.removed && t('pages.users.removed'),
  ];
  return (
    <>
      {standing.filter(Boolean).join(' · ')}
      {user.last_activity_at && (
        <>
          {' · '}
          {tNode('pages.users.last_seen', { when: <RelTime at={user.last_activity_at} className="" /> })}
        </>
      )}
    </>
  );
}

function UserTotals({ totals = {} }: Pick<UserDetail, 'totals'>) {
  return (
    <StatTiles>
      <StatTile label={t('terms.watch_time')} value={duration(totals.watch_s)} title={durationExact(totals.watch_s)} />
      <StatTile
        label={t('pages.users.plays')}
        value={compact(totals.plays)}
        title={num(totals.plays)}
        hint={t('pages.users.different_titles', { count: totals.distinct_items })}
      />
      <StatTile label={t('pages.users.movies')} value={compact(totals.movies)} hint={t('pages.users.plays_hint')} />
      <StatTile
        label={t('pages.users.episodes')}
        value={compact(totals.episodes)}
        hint={totals.tracks ? t('pages.users.and_music_plays', { count: totals.tracks }) : t('pages.users.plays_hint')}
      />
    </StatTiles>
  );
}

/** What they watch, when, and on what. */
function Habits({ detail }: { detail: UserDetail }) {
  const byWatchTime = t('pages.users.by_watch_time');
  return (
    <>
      <div className="grid-2">
        <Card title={t('pages.users.top_series')} sub={byWatchTime}><TopList rows={detail.top_series} /></Card>
        <Card title={t('pages.users.top_movies')} sub={byWatchTime}><TopList rows={detail.top_movies} /></Card>
      </div>
      <HeatmapCard data={detail.heatmap} title={t('pages.users.when_watches', { name: detail.user.name })} />
      <div className="grid-2">
        <Card title={t('pages.users.play_methods')} sub={t('pages.users.share_of_plays')}>
          <MethodsBar methods={detail.methods} />
        </Card>
        <Card title={t('pages.users.clients')} sub={t('pages.users.by_plays')}>
          <BucketList buckets={detail.clients} />
        </Card>
      </div>
    </>
  );
}

function ComingUpCard({ id, entries }: { id: string; entries: UpcomingEntry[] | undefined }) {
  if (!entries?.length) return null;
  const whose = can('see_everyone') ? `&user_id=${encodeURIComponent(id)}` : '';
  const calendar = (
    <Button variant="ghost" size="sm" href={`/pipeline?tab=upcoming&mine=1${whose}`}>
      {t('pages.users.calendar')}
    </Button>
  );
  return (
    <Card
      className="card-agenda"
      title={t('pages.users.coming_up')}
      sub={t('pages.users.coming_up_sub')}
      actions={calendar}
    >
      <Agenda entries={entries.slice(0, 8)} />
    </Card>
  );
}

interface RecentPlaysProps { id: string; period: Period; plays: Play[]; onDeleted: () => void }

function RecentPlays({ id, period, plays, onDeleted }: RecentPlaysProps) {
  const all = (
    <Button variant="ghost" size="sm" href={`/activity?user_id=${encodeURIComponent(id)}&${inLink(period)}`}>
      {t('pages.users.view_all')}
    </Button>
  );
  return (
    <Card flush title={t('pages.users.recent_plays')} actions={all}>
      <PlaysTable
        plays={plays}
        showUser={false}
        empty={t('plays_table.empty_range')}
        onOpen={(play) => openPlayModal(play, { onDeleted })}
      />
    </Card>
  );
}

function UserSkeleton() {
  return (
    <>
      <SkeletonTiles />
      <SkeletonCard height={260} />
      <div className="grid-2">
        <SkeletonCard rows={4} />
        <SkeletonCard rows={4} />
      </div>
    </>
  );
}
