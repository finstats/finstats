// Simple mode's Users and a person's page. The list (with see_everyone) is everybody in a table: when they were last
// seen, from where and on what, what they last played and how much. A person's page has their global figures, the apps
// they play on, what they watched lately, their history and (with see_network) the addresses they played from.

import { type Column, DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { TileStat, TileStats } from '@/components/ui/tile-stat';
import { Avatar } from '@/components/media';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { dateTime, num, relTime } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { can, me } from '@/lib/state';
import type { Play, Stamp, TopRow } from '@/lib/types';
import { networkName } from '@/simple/activity';
import { HistoryList } from '@/simple/history';
import { ClientTile, longDuration } from '@/simple/platform';
import {
  Box, GlobalFigures, playsUnit, ProfileHead, RecentlyWatched, RecentlyWatchedWaiting, type Tab, TilesWaiting,
} from '@/simple/profile';
import { WaitingTable } from '@/simple/waiting-table';

// ---------------------------------------------------------------- everybody

const loadUsers = (signal: AbortSignal): Promise<{ users?: any[] }> => api.get('/users', { days: 0 }, { signal });
export const prefetchUsers: Prefetch = ({ signal }) => [() => loadUsers(signal)];

export function UsersPage() {
  useTitle(t('simple.nav.users'));
  const view = useData(loadUsers);
  return (
    <>
      <div className="simple-panel-head">
        <h1 className="simple-page-title"><Icon name="users" size={22} />{t('simple.users.all')}</h1>
      </div>
      <div className="simple-panel">
        <div id="simple-users-table">
          <DataView view={view} skeleton={<WaitingTable rows={8} columns={columns()} />}>
            {(answer) => <UsersTable users={(answer.users ?? []).filter((user) => !user.removed)} />}
          </DataView>
        </div>
      </div>
    </>
  );
}

function UsersTable({ users }: { users: any[] }) {
  return (
    <>
      <DataTable className="simple-table" hover rows={users} rowKey={(user) => user.id} columns={columns()} />
      <div className="simple-table__foot">
        <span className="simple-table__count">{t('simple.users.showing', { shown: users.length, total: users.length })}</span>
      </div>
    </>
  );
}

const lastSeen = (user: any): Stamp => Math.max(user.last_activity_at || 0, user.last_played_at || 0);

const columns = (): (Column<any> | false)[] => [
  {
    key: 'picture',
    header: '',
    sort: false,
    className: 'simple-table__icon',
    cell: (user) => <Avatar id={user.id} name={user.name} size={36} hasImage={user.has_image} />,
  },
  { key: 'name', header: t('plays_table.user'), cell: (user) => <a href={`/users/${user.id}`}>{user.name}</a> },
  { key: 'seen', header: t('simple.users.col.last_seen'), value: lastSeen, cell: (user) => relTime(lastSeen(user)) },
  can('see_network') && {
    key: 'ip',
    header: t('simple.users.col.last_ip'),
    className: 'mono',
    cell: (user) => user.last_ip || t('simple.history.na'),
  },
  { key: 'platform', header: t('simple.users.col.last_platform'), cell: (user) => user.last_client },
  { key: 'player', header: t('simple.users.col.last_player'), cell: (user) => user.last_device },
  { key: 'played', header: t('simple.users.col.last_played'), cell: (user) => <LastPlayed user={user} /> },
  { key: 'plays', header: t('simple.users.col.total_plays'), value: (user) => user.plays || 0, cell: (user) => num(user.plays) },
  {
    key: 'duration',
    header: t('simple.users.col.total_duration'),
    value: (user) => user.watch_s || 0,
    cell: (user) => longDuration(user.watch_s),
  },
];

function LastPlayed({ user }: { user: any }) {
  if (!user.last_item_id || user.last_item_exists === false) return <>{user.last_item_name || t('simple.history.na')}</>;
  return <a href={`/items/${user.last_item_id}`}>{user.last_item_name}</a>;
}

// ---------------------------------------------------------------- one person

interface UserAnswer {
  user: any;
  spans: any[];
  clients: { rows: TopRow[] };
  recent: { rows?: Play[] };
}

/** A person, their four figures and who they are in one answer. */
const loadSpans = (id: string, signal: AbortSignal) => api.get('/stats/spans', { user_id: id }, { signal });

async function loadUser(id: string, signal: AbortSignal): Promise<UserAnswer> {
  const [{ user, spans }, clients, recent] = await Promise.all([
    loadSpans(id, signal),
    api.get('/stats/top', { days: 0, kind: 'clients', user_id: id, limit: 24, sort: 'plays' }, { signal }),
    api.get('/activity', { days: 0, user_id: id, page: 1, per_page: 30 }, { signal }),
  ]);
  return { user, spans, clients, recent };
}
export const prefetchUser: Prefetch = ({ params, signal }) => [() => loadUser(params.id!, signal)];

type View = 'profile' | 'history' | 'ips';

export function UserPage({ params, query }: PageProps) {
  const id = params.id!, tab = query.get('tab');
  // Somebody else's page, for a person who may see only their own: every list on it would be narrowed to their own
  // plays by the server, and the History tab showed exactly that under the other person's address.
  if (!can('see_everyone') && id !== me().id) return <NobodyThere />;
  if (tab === 'history') return <UserHistory id={id} />;
  if (tab === 'ips' && can('see_network')) return <UserAddresses id={id} />;
  return <UserProfile id={id} />;
}

function NobodyThere() {
  useTitle(t('not_found.page_title'));
  return <Missing />;
}
const Missing = () => <EmptyState title={t('simple.users.missing_title')}>{t('simple.users.missing_text')}</EmptyState>;

interface UserHeadProps {
  id: string;
  view: View;
  /** Not known yet, or not there. */
  user: any;
  waiting: boolean;
}

/** The header of all their tabs. One's own name is known before any answer; anybody else's is waited for in the same shape. */
function UserHead({ id, view, user, waiting }: UserHeadProps) {
  const known = user ?? (id === me().id ? me() : null);
  useTitle(known?.name);
  if (!known && !waiting) return null;

  const tabs: Tab[] = [
    { label: t('simple.profile.tab_profile'), href: `/users/${id}`, current: view === 'profile' },
    { label: t('simple.nav.history'), href: `/users/${id}?tab=history`, current: view === 'history' },
  ];
  if (can('see_network')) tabs.push({ label: t('simple.users.ip_addresses'), href: `/users/${id}?tab=ips`, current: view === 'ips' });
  return (
    <ProfileHead
      picture={known && <Avatar id={known.id} name={known.name} size={80} hasImage={known.has_image} />}
      name={known?.name}
      tabs={tabs}
    />
  );
}

function UserProfile({ id }: { id: string }) {
  const view = useData((signal) => loadUser(id, signal));
  return (
    <>
      <div><UserHead id={id} view="profile" user={view.data?.user} waiting={view.waiting} /></div>
      <DataView view={view} skeleton={<ProfileWaiting />}>
        {({ user, spans, clients, recent }) => {
          if (!user) return <Missing />;
          return (
            <>
              <GlobalFigures spans={spans} />
              {clients.rows.length > 0 && <Apps apps={clients.rows} />}
              <RecentlyWatched id="simple-user-recent" plays={recent.rows ?? []} />
            </>
          );
        }}
      </DataView>
    </>
  );
}

function ProfileWaiting() {
  return (
    <>
      <GlobalFigures />
      <Box id="simple-player-stats" title={t('simple.users.player_stats')} icon="monitor"><TilesWaiting count={2} /></Box>
      <RecentlyWatchedWaiting id="simple-user-recent" />
    </>
  );
}

/** The apps they play on. */
function Apps({ apps }: { apps: TopRow[] }) {
  return (
    <Box id="simple-player-stats" title={t('simple.users.player_stats')} icon="monitor">
      <TileStats>
        {apps.map((app) => (
          <TileStat
            key={app.name}
            picture={<ClientTile client={app.name} size={80} />}
            name={app.name}
            figure={num(app.plays)}
            unit={playsUnit(app.plays)}
          />
        ))}
      </TileStats>
    </Box>
  );
}

// ---------------------------------------------------------------- their other tabs: the header needs only the name, and
// each asks for its own list

/** Who they are, for the header alone; a name that cannot be had leaves the list to say what is wrong. */
function HeadAlone({ id, view }: { id: string; view: View }) {
  const { data, waiting } = useData((signal) => loadSpans(id, signal));
  return <UserHead id={id} view={view} user={data?.user} waiting={waiting} />;
}

function UserHistory({ id }: { id: string }) {
  return (
    <>
      <div><HeadAlone id={id} view="history" /></div>
      <div>
        <HistoryList
          id="simple-user-history"
          heading={<h2 className="simple-page-title">{t('simple.nav.history')}</h2>}
          fixed={{ user_id: id }}
        />
      </div>
    </>
  );
}

interface Address {
  ip: string;
  is_local?: boolean | null;
  first_seen?: Stamp | null;
  last_seen?: Stamp | null;
  plays: number;
}

const loadAddresses = (id: string, signal: AbortSignal): Promise<{ ips?: Address[] }> =>
  api.get(`/users/${encodeURIComponent(id)}`, { days: 0 }, { signal });

function UserAddresses({ id }: { id: string }) {
  const view = useData((signal) => loadAddresses(id, signal));
  return (
    <>
      <div><HeadAlone id={id} view="ips" /></div>
      <div>
        <Box id="simple-ip-box" title={t('simple.users.ip_addresses')} icon="globe">
          <div id="simple-ips">
            <DataView view={view} skeleton={<WaitingTable rows={4} columns={ADDRESS_COLUMNS} />}>
              {({ ips = [] }) => (
                <DataTable
                  className="simple-table"
                  hover
                  rows={ips}
                  rowKey={(address) => address.ip}
                  columns={ADDRESS_COLUMNS}
                  empty={<p className="simple-empty">{t('simple.users.no_addresses')}</p>}
                />
              )}
            </DataView>
          </div>
        </Box>
      </div>
    </>
  );
}

const ADDRESS_COLUMNS: Column<Address>[] = [
  { key: 'ip', header: t('simple.history.col.ip'), className: 'mono', cell: (address) => address.ip },
  { key: 'network', header: t('simple.users.col.network'), cell: (address) => networkName(address.is_local) },
  {
    key: 'first',
    header: t('simple.users.col.first_seen'),
    value: (address) => address.first_seen || 0,
    cell: (address) => (address.first_seen ? dateTime(address.first_seen) : ''),
  },
  {
    key: 'last',
    header: t('simple.users.col.last_seen'),
    value: (address) => address.last_seen || 0,
    cell: (address) => (address.last_seen ? relTime(address.last_seen) : ''),
  },
  { key: 'plays', header: t('simple.home.col.plays'), cell: (address) => num(address.plays) },
];
