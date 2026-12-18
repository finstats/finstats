// The dashboard's cards about what is new rather than what was played. Each is there only when it has something to show.

import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { ShelfCard } from '@/components/cards';
import { type Downloads, DownloadsList, loadDownloads, nothingDownloading } from '@/components/downloads';
import { Poster, typed } from '@/components/media';
import { RelTime } from '@/components/time';
import { entryKey, EntryCard, entryName, entryTitle, loadUpcoming, type UpcomingEntry } from '@/components/upcoming';
import { watchable, WatchToggle } from '@/components/watchlist';
import { api, soft } from '@/lib/api';
import { useData } from '@/lib/data';
import { useFollow } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { can, state } from '@/lib/state';
import type { Stamp } from '@/lib/types';

// ---------------------------------------------------------------- recently added

/** A title that came to the libraries, or a show that got episodes. */
interface Arrival {
  id: string;
  kind: string;
  type: string;
  name: string;
  sub?: string | null;
  image_item_id?: string | null;
  added_at: Stamp;
  /** Of a show: how many episodes came, of how many seasons, and which, when it was one. */
  episodes?: number;
  episode_number?: number | null;
  seasons?: number;
  season?: number | null;
}

export const loadArrivals = (signal: AbortSignal): Promise<{ items?: Arrival[] } | null> =>
  soft(api.get('/library/recent', { limit: 30 }, { signal }));

export function RecentlyAdded({ arrivals }: { arrivals: { items?: Arrival[] } | null | undefined }) {
  if (!arrivals?.items?.length) return null;
  return (
    <ShelfCard
      title={t('pages.dashboard.recent.title')}
      sub={t('pages.dashboard.recent.sub')}
      label={t('pages.dashboard.recent.aria')}
    >
      {arrivals.items.map((arrival) => <ArrivalCard key={`${arrival.kind}:${arrival.id}`} arrival={arrival} />)}
    </ShelfCard>
  );
}

function ArrivalCard({ arrival }: { arrival: Arrival }) {
  const { id, kind, type, name, image_item_id, added_at } = arrival;
  const ofShow = kind === 'episodes';
  const place = whereItBelongs(arrival);
  return (
    <>
      <a className="shelf-card" href={`/items/${id}`} {...typed(ofShow ? 'Series' : type)}>
        <Poster id={image_item_id || id} name={name} width={300} size="grid" ring />
        <span className="shelf-when"><RelTime at={added_at} className="" /></span>
        <span className="shelf-name">{name}</span>
        {place && <span className="shelf-sub">{place}</span>}
        <span className="shelf-sub">{whatArrived(arrival)}</span>
      </a>
      {/* Beside the card's link, not inside it: a button in a link is two controls in one. */}
      {(ofShow || watchable(type)) && <WatchToggle title={{ item_id: id }} compact name={name} />}
    </>
  );
}

/** The season or seasons a show's new episodes are of, or what a title is by: its year, its artist. */
function whereItBelongs({ kind, sub, seasons, season }: Arrival): string | null | undefined {
  if (kind !== 'episodes') return sub;
  if (seasons && seasons > 1) return t('terms.season', { count: seasons });
  if (season == null) return null;
  return season === 0 ? t('server.timeline.specials') : t('pages.item.season_n', { number: String(season) });
}

const KINDS = ['Movie', 'MusicAlbum', 'MusicVideo', 'Video', 'Book', 'AudioBook'];

function whatArrived({ kind, type, episodes, episode_number }: Arrival): string {
  if (kind !== 'episodes') return KINDS.includes(type) ? t(`pages.dashboard.arrived.${type}`) : type;
  if (episodes === 1 && episode_number != null) {
    return t('pages.dashboard.arrived.episode_number', { number: episode_number });
  }
  return t('terms.episode', { count: episodes });
}

// ---------------------------------------------------------------- coming up

/** What Sonarr and Radarr expect this week. Nothing is asked when neither is connected. */
export const loadComing = async (signal: AbortSignal) =>
  (state.user?.features?.upcoming ? soft(loadUpcoming({ days: 7 }, signal)) : null);

export function ComingUp({ entries }: { entries: UpcomingEntry[] | undefined }) {
  if (!entries?.length) return null;
  const calendar = (
    <Button variant="ghost" size="sm" href="/pipeline?tab=upcoming">
      {t('pages.dashboard.coming.calendar')}
    </Button>
  );
  return (
    <ShelfCard
      title={t('pages.dashboard.coming.title')}
      sub={t('pages.dashboard.coming.sub')}
      label={t('pages.dashboard.coming.aria')}
      actions={calendar}
    >
      {entries.slice(0, 30).map((entry) => <ComingCard key={entryKey(entry)} entry={entry} />)}
    </ShelfCard>
  );
}

function ComingCard({ entry }: { entry: UpcomingEntry }) {
  return (
    <>
      <EntryCard entry={entry} />
      <WatchToggle title={entryTitle(entry)} compact name={entryName(entry)} />
    </>
  );
}

// ---------------------------------------------------------------- downloading now

/** What is on its way in, live, for who may see it. */
export function useDownloads(): Downloads | null | undefined {
  const allowed = !!state.user?.features?.downloads && can('see_downloads');
  const { data, reload, show } = useData(async (signal) => (allowed ? loadDownloads(signal) : null));
  useFollow(allowed ? 'downloads' : null, { poll: reload, every: 5000, onData: show });
  return data;
}

export function DownloadingNow({ downloads }: { downloads: Downloads | null | undefined }) {
  if (!downloads || nothingDownloading(downloads)) return null;
  const all = (
    <Button variant="ghost" size="sm" href="/pipeline?tab=downloads">
      {t('pages.dashboard.downloads.all')}
    </Button>
  );
  return (
    <Card
      className="dl-card"
      title={t('pages.dashboard.downloads.title')}
      sub={t('pages.dashboard.downloads.sub')}
      actions={all}
    >
      <DownloadsList downloads={downloads} limit={5} />
    </Card>
  );
}
