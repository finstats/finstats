// /users/:id/watchlist: the films and shows somebody means to watch, grouped by where each one stands now. Only ever
// one's own: the server answers the caller's list whatever the address says, so somebody else's address opens yours.

import { useLayoutEffect, useState } from 'react';
import { PersonHeader, Poster } from '@/components/media';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty';
import { ErrorState } from '@/components/ui/error';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { Skeleton } from '@/components/ui/skeleton';
import { type ArrPoster, dayName, daysAway, UpcomingPoster } from '@/components/upcoming';
import { useWatchlistChange } from '@/components/watchlist';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { navigate, type PageProps, type Prefetch } from '@/lib/router';
import { me } from '@/lib/state';
import { UserTabs } from '@/pages/users';

// Where each title stands, in the order a person would look: what they are part-way through first, what is already
// watched last. The state names are the server's (the HTTP API page in github.com/finstats/docs).
const GROUPS = ['started', 'on_server', 'coming_up', 'requested', 'not_on_server', 'left_library', 'watched'] as const;

interface Entry {
  id: number;
  kind: 'Movie' | 'Series';
  title: string;
  year?: number | null;
  item_id?: string | null;
  poster?: ArrPoster | null;
  state: typeof GROUPS[number];
  progress?: { seen: number; total: number } | null;
  request?: { by_you?: boolean; user_name?: string | null } | null;
  next?: { day?: string | null } | null;
}
interface Owner { id: string; name: string; has_image?: boolean }
interface Watchlist { user: Owner; entries: Entry[] }

const loadWatchlist = (signal: AbortSignal): Promise<Watchlist> => api.get('/me/watchlist', null, { signal });
export const prefetchWatchlist: Prefetch = ({ signal }) => [() => loadWatchlist(signal)];

export function WatchlistPage({ params }: PageProps) {
  // A watchlist is its owner's alone: there is no address for anybody else's.
  const isMine = params.id === me().id;
  useLayoutEffect(() => { if (!isMine) navigate(`/users/${me().id}/watchlist`, { replace: true }); }, []);
  return isMine ? <OwnWatchlist /> : null;
}

function OwnWatchlist() {
  const view = useData(loadWatchlist);
  const owner = view.data?.user;
  useTitle(owner ? t('pages.watchlist.page_title', { name: owner.name }) : t('terms.watchlist'));
  // The search over this page, and a title's menu on it, change the list too.
  useWatchlistChange(view.reload);

  return (
    <>
      <div>
        {view.error ? <PageHeader title={t('terms.watchlist')} /> : <PersonHeader person={owner ?? { id: me().id }} sub={t('pages.watchlist.sub')} />}
      </div>
      <UserTabs id={me().id} current="watchlist" />
      <DataView view={view} skeleton={<SkeletonGrid />}>
        {({ entries }) => <Groups entries={entries || []} onChange={view.reload} />}
      </DataView>
    </>
  );
}

function SkeletonGrid() {
  return <div className="wl-grid">{[0, 1, 2, 3, 4, 5].map((i) => <Skeleton key={i} className="wl-sk" />)}</div>;
}

function Groups({ entries, onChange }: { entries: Entry[]; onChange: () => void }) {
  const [failed, setFailed] = useState<unknown>(null);
  if (!entries.length) return <EmptyState title={t('pages.watchlist.empty_title')}>{t('pages.watchlist.empty_sub')}</EmptyState>;

  return (
    <>
      {!!failed && <ErrorState error={failed} onRetry={() => { setFailed(null); onChange(); }} />}
      {GROUPS.map((state) => {
        const label = t(`pages.watchlist.group.${state}`);
        const group = entries.filter((entry) => entry.state === state);
        if (!group.length) return null;
        return (
          <section key={state} className="wl-group" aria-label={label}>
            <h2 className="wl-group-head">{label}<span className="wl-count">{group.length}</span></h2>
            <ul className="wl-grid">
              {group.map((entry) => <Card key={entry.id} entry={entry} onRemoved={onChange} onFailed={setFailed} />)}
            </ul>
          </section>
        );
      })}
    </>
  );
}

interface CardProps { entry: Entry; onRemoved: () => void; onFailed: (error: unknown) => void }

function Card({ entry, onRemoved, onFailed }: CardProps) {
  const { id, title, year, kind, state, poster } = entry;
  const [removing, setRemoving] = useState(false);
  const href = entry.item_id ? `/items/${entry.item_id}` : null;
  const picture = poster?.item_id
    ? <Poster id={poster.item_id} name={title} width={300} size="grid" ring />
    : <UpcomingPoster entry={entry} width={300} size="grid" ring />;

  async function remove() {
    setRemoving(true);
    try {
      await api.del(`/me/watchlist/${id}`);
      onRemoved();
    } catch (e) {
      setRemoving(false);
      onFailed(e);
    }
  }

  return (
    <li className="wl-card">
      {href
        ? <a className="wl-poster" href={href} tabIndex={-1} aria-hidden="true">{picture}</a>
        : <span className="wl-poster">{picture}</span>}
      {href ? <a className="wl-name" href={href}>{title}</a> : <span className="wl-name">{title}</span>}
      <span className="wl-sub">
        {year ? `${year} · ` : ''}
        {kind === 'Series' ? t('pages.watchlist.kind_show') : t('pages.watchlist.kind_film')}
      </span>
      <span className={cn('wl-state', (state === 'coming_up' || state === 'started') && 'is-live')}>{stateWords(entry)}</span>
      <Button
        variant="icon"
        className="wl-remove"
        aria-label={t('pages.watchlist.remove_aria', { title })}
        title={t('pages.watchlist.remove')}
        disabled={removing}
        onClick={remove}
      >
        <Icon name="x" size={15} />
      </Button>
    </li>
  );
}

/** "5 of 26 episodes", "Coming up Friday", "Requested by bob": where one title stands, in words. */
function stateWords({ state, progress, request, next }: Entry): string {
  switch (state) {
    case 'watched':
      return progress && progress.total > 1 ? t('pages.watchlist.state.all_watched', { count: progress.total }) : t('pages.watchlist.group.watched');
    case 'started':
      return progress ? t('pages.watchlist.state.progress', { seen: progress.seen, count: progress.total }) : t('pages.watchlist.group.started');
    case 'on_server':
      return t('pages.watchlist.group.on_server');
    case 'requested':
      if (request?.by_you) return t('pages.watchlist.state.requested_by_you');
      return request?.user_name ? t('pages.watchlist.state.requested_by', { name: request.user_name }) : t('pages.watchlist.group.requested');
    case 'coming_up':
      return next?.day ? comingWords(next.day) : t('pages.watchlist.group.coming_up');
    case 'left_library':
      return t('pages.watchlist.group.left_library');
    default:
      return t('pages.watchlist.group.not_on_server');
  }
}

function comingWords(day: string): string {
  const away = daysAway(day);
  if (away === 0) return t('pages.watchlist.state.coming_today');
  if (away === 1) return t('pages.watchlist.state.coming_tomorrow');
  return t('pages.watchlist.state.coming_on', { day: dayName(day) });
}
