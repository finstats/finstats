// Simple mode's home, top to bottom: what is playing, the watch statistics, what each library holds, and what arrived
// lately. Every card reads an endpoint another page reads, through the same scoping, and hides itself when it is empty.

import { useState } from 'react';
import { MediaCard } from '@/components/ui/media-card';
import { Segmented } from '@/components/ui/segmented';
import { Shelf } from '@/components/ui/shelf';
import { StatCard, StatCards } from '@/components/ui/stat-card';
import { Tile } from '@/components/ui/tile-stat';
import { Poster } from '@/components/media';
import { api, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { num, relTime } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { Activity } from '@/simple/activity';
import { libraryIcon } from '@/simple/platform';
import { ShelfWaiting } from '@/simple/profile';
import { Section } from '@/simple/section';
import { StatCardWaiting } from '@/simple/stat-card-waiting';
import { loadStats, statsScope, WatchStatistics } from '@/simple/watch-statistics';

interface Arrival {
  id: string;
  name: string;
  /** `episodes` for new episodes of a show, as one card. */
  kind?: string;
  episodes?: number;
  episode_number?: number | null;
  sub?: string | null;
  image_item_id?: string | null;
  added_at?: number | null;
}

const loadLibraries = (signal: AbortSignal): Promise<{ libraries?: any[] }> => api.get('/libraries', { days: 0 }, { signal });
const loadArrivals = (kind: string, signal: AbortSignal): Promise<{ items?: Arrival[] } | null> =>
  soft(api.get('/library/recent', { limit: 30, kind }, { signal }));

export const prefetchHome: Prefetch = ({ query, signal }) => [
  () => loadStats(statsScope(query), signal),
  () => loadLibraries(signal),
  () => loadArrivals('', signal),
];

export function HomePage({ query }: PageProps) {
  useTitle(t('simple.nav.home'));
  return (
    <>
      <Activity />
      <WatchStatistics query={query} />
      <LibraryStatistics />
      <RecentlyAdded />
    </>
  );
}

// ---------------------------------------------------------------- what each library holds

const COUNTS: [field: string, name: string][] = [
  ['movie_count', t('simple.home.count.movies')],
  ['series_count', t('simple.home.count.shows')],
  ['season_count', t('simple.home.count.seasons')],
  ['episode_count', t('simple.home.count.episodes')],
  ['artist_count', t('simple.home.count.artists')],
  ['album_count', t('simple.home.count.albums')],
  ['track_count', t('simple.home.count.tracks')],
];

/** About the libraries themselves, so the filters above do not apply. */
function LibraryStatistics() {
  const view = useData(loadLibraries);
  const libraries = view.data?.libraries?.filter((library) => !library.removed);
  return (
    <Section id="simple-libraries" title={t('simple.home.library_statistics')} hidden={libraries?.length === 0}>
      <DataView view={view} skeleton={<StatCards>{[1, 2, 3].map((i) => <StatCardWaiting key={i} rows={4} />)}</StatCards>}>
        {() => !!libraries?.length && (
          <StatCards>{libraries.map((library) => <LibraryCard key={library.id} library={library} />)}</StatCards>
        )}
      </DataView>
    </Section>
  );
}

function LibraryCard({ library }: { library: any }) {
  const counts = COUNTS.filter(([field]) => library[field] > 0).map(([field, name]) => ({ name, value: num(library[field]) }));
  if (!counts.length) counts.push({ name: t('simple.home.count.items'), value: num(library.item_count) });
  const lastPlayed = library.last_played_at ? relTime(library.last_played_at) : t('simple.home.count.never');
  return (
    <StatCard
      data-library={library.id}
      title={library.name}
      ranked={false}
      picture={
        <a href={`/libraries/${library.id}`} aria-label={library.name}>
          <Tile icon={libraryIcon(library.collection_type)} size={64} />
        </a>
      }
      rows={[...counts, { name: t('simple.home.count.last_played'), value: lastPlayed }]}
    />
  );
}

// ---------------------------------------------------------------- what arrived lately

const KINDS = [
  { value: '', label: t('simple.history.kind.all') },
  { value: 'movies', label: t('simple.history.kind.movies') },
  { value: 'shows', label: t('simple.history.kind.shows') },
  { value: 'music', label: t('simple.history.kind.music') },
];

function RecentlyAdded() {
  const [kind, setKind] = useState('');
  const view = useData((signal) => loadArrivals(kind, signal), [kind]);
  const title = t('simple.home.recently_added');
  return (
    <Section
      id="simple-recent"
      className="simple-section simple-recent"
      title={title}
      tools={<Segmented label={title} value={kind} options={KINDS} onChange={setKind} />}
    >
      <DataView view={view} skeleton={<ShelfWaiting label={title} />}>
        {(arrivals) => {
          if (!arrivals?.items?.length) return <p className="simple-empty">{t('simple.home.nothing_added')}</p>;
          return <Shelf label={title}>{arrivals.items.map((arrival) => <ArrivalCard key={arrival.id} arrival={arrival} />)}</Shelf>;
        }}
      </DataView>
    </Section>
  );
}

function ArrivalCard({ arrival }: { arrival: Arrival }) {
  const { id, name, image_item_id, added_at } = arrival;
  return (
    <MediaCard
      href={`/items/${id}`}
      poster={<Poster id={image_item_id || id} name={name} width={240} size="grid" />}
      name={name}
      sub={[whatArrived(arrival), relTime(added_at)].filter(Boolean).join(' · ')}
    />
  );
}

/** "Episode 4", "3 episodes", or what the server says of a title of any other kind. */
function whatArrived({ kind, sub, episodes = 0, episode_number: number }: Arrival): string | null | undefined {
  if (kind !== 'episodes') return sub;
  if (episodes === 1 && number != null) return t('simple.home.episode_n', { number: String(number) });
  return t('terms.episode', { count: episodes });
}
