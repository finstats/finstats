// Simple mode's Libraries and a library's page. The list is every library in a table: what it holds, what was played last
// and how much. A library's page has its global figures, the people who watch it most, what was watched in it lately,
// and its own history.

import type { ReactNode } from 'react';
import { type Column, DataTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { Tile, TileStat, TileStats } from '@/components/ui/tile-stat';
import { Avatar } from '@/components/media';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { num, relTime } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { can } from '@/lib/state';
import type { Play, TopRow } from '@/lib/types';
import { HistoryList, TitleWithKind } from '@/simple/history';
import { libraryIcon, longDuration } from '@/simple/platform';
import {
  Box, GlobalFigures, playsUnit, ProfileHead, RecentlyWatched, RecentlyWatchedWaiting, ViewersWaiting,
} from '@/simple/profile';
import { WaitingTable } from '@/simple/waiting-table';

// ---------------------------------------------------------------- every library

const loadLibraries = (signal: AbortSignal): Promise<{ libraries?: any[] }> => api.get('/libraries', { days: 0 }, { signal });
export const prefetchLibraries: Prefetch = ({ signal }) => [() => loadLibraries(signal)];

export function LibrariesPage() {
  useTitle(t('simple.nav.libraries'));
  const view = useData(loadLibraries);
  return (
    <>
      <div className="simple-panel-head">
        <h1 className="simple-page-title"><Icon name="library" size={22} />{t('simple.libraries.all')}</h1>
      </div>
      <div className="simple-panel">
        <div id="simple-libraries-table">
          <DataView view={view} skeleton={<WaitingTable rows={5} columns={COLUMNS} />}>
            {(answer) => <LibrariesTable libraries={(answer.libraries ?? []).filter((library) => !library.removed)} />}
          </DataView>
        </div>
      </div>
    </>
  );
}

function LibrariesTable({ libraries }: { libraries: any[] }) {
  if (!libraries.length) return <p className="simple-empty">{t('simple.libraries.empty')}</p>;
  return (
    <>
      <DataTable className="simple-table" hover rows={libraries} rowKey={(library) => library.id} columns={COLUMNS} />
      <div className="simple-table__foot">
        <span className="simple-table__count">
          {t('simple.libraries.showing', { shown: libraries.length, total: libraries.length })}
        </span>
      </div>
    </>
  );
}

const TYPES: Record<string, string> = {
  movies: t('simple.libraries.type.movies'),
  tvshows: t('simple.libraries.type.tvshows'),
  music: t('simple.libraries.type.music'),
  musicvideos: t('simple.libraries.type.musicvideos'),
  books: t('simple.libraries.type.books'),
  homevideos: t('simple.libraries.type.homevideos'),
  boxsets: t('simple.libraries.type.boxsets'),
};

/** What a library holds, in the three columns a classic stats server gives it: titles, then seasons or albums, then
 *  episodes or tracks. */
function holds(library: any): [titles: number, seasons?: number, episodes?: number] {
  const { collection_type: type, series_count, track_count } = library;
  if (type === 'tvshows' || series_count) return [series_count, library.season_count, library.episode_count];
  if (type === 'music' || track_count) return [library.artist_count, library.album_count, track_count];
  return [library.movie_count || library.item_count];
}

/** A column of numbers, nothing written for nought. */
const amount = (key: string, header: string, of: (library: any) => number | null | undefined): Column<any> => ({
  key,
  header,
  value: (library) => of(library) || 0,
  cell: (library) => (of(library) ? num(of(library)) : ''),
});

const COLUMNS: Column<any>[] = [
  {
    key: 'icon',
    header: '',
    sort: false,
    className: 'simple-table__icon',
    cell: (library) => <Icon name={libraryIcon(library.collection_type)} size={22} />,
  },
  { key: 'name', header: t('simple.libraries.col.name'), cell: (library) => <a href={`/libraries/${library.id}`}>{library.name}</a> },
  { key: 'type', header: t('simple.libraries.col.type'), cell: (library) => TYPES[library.collection_type] ?? library.collection_type },
  amount('titles', t('simple.libraries.col.titles'), (library) => holds(library)[0]),
  amount('seasons', t('simple.libraries.col.seasons'), (library) => holds(library)[1]),
  amount('episodes', t('simple.libraries.col.episodes'), (library) => holds(library)[2]),
  {
    key: 'accessed',
    header: t('simple.libraries.col.last_accessed'),
    value: (library) => library.last_played_at || 0,
    cell: (library) => relTime(library.last_played_at),
  },
  { key: 'played', header: t('simple.users.col.last_played'), cell: lastPlayed },
  amount('plays', t('simple.users.col.total_plays'), (library) => library.plays),
  {
    key: 'duration',
    header: t('simple.users.col.total_duration'),
    value: (library) => library.watch_s || 0,
    cell: (library) => longDuration(library.watch_s),
  },
];

function lastPlayed(library: any): ReactNode {
  const { last_item_id: id, last_item_name: name, last_series_name: series, last_item_type: type, last_item_exists: exists } = library;
  if (!id) return <span className="muted">{t('simple.history.na')}</span>;
  return <TitleWithKind id={exists === false ? null : id} type={type} name={series ? `${series} - ${name}` : name} />;
}

// ---------------------------------------------------------------- one library

interface LibraryAnswer {
  library: any;
  spans: any[];
  /** Who watches it; null without see_everyone. */
  users: { rows: TopRow[] } | null;
  recent: { rows?: Play[] };
}

/** A library, its four figures and which it is in one answer. */
const loadSpans = (id: string, signal: AbortSignal) => api.get('/stats/spans', { library_id: id }, { signal });

async function loadLibrary(id: string, signal: AbortSignal): Promise<LibraryAnswer> {
  const [{ library, spans }, users, recent] = await Promise.all([
    loadSpans(id, signal),
    can('see_everyone') ? api.get('/stats/top', { days: 0, kind: 'users', library_id: id, limit: 24, sort: 'plays' }, { signal }) : null,
    api.get('/activity', { days: 0, library_id: id, page: 1, per_page: 30 }, { signal }),
  ]);
  return { library, spans, users, recent };
}
export const prefetchLibrary: Prefetch = ({ params, signal }) => [() => loadLibrary(params.id!, signal)];

export function LibraryPage({ params, query }: PageProps) {
  const id = params.id!;
  return query.get('tab') === 'history' ? <LibraryHistory id={id} /> : <LibraryProfile id={id} />;
}

/** The header of both its tabs. Without a library it waits for one, in the same shape. */
function LibraryHead({ id, library, history = false }: { id: string; library?: any; history?: boolean }) {
  return (
    <ProfileHead
      picture={library && <Tile icon={libraryIcon(library.collection_type)} size={80} />}
      name={library?.name}
      tabs={[
        { label: t('simple.profile.tab_profile'), href: `/libraries/${id}`, current: !history },
        { label: t('simple.nav.history'), href: `/libraries/${id}?tab=history`, current: history },
      ]}
    />
  );
}

function LibraryProfile({ id }: { id: string }) {
  const view = useData((signal) => loadLibrary(id, signal));
  const library = view.data?.library;
  useTitle(library?.name);
  return (
    <>
      <div>{(library || view.waiting) && <LibraryHead id={id} library={library} />}</div>
      <DataView view={view} skeleton={<ProfileWaiting />}>
        {(answer) => {
          if (!answer.library) {
            return <EmptyState title={t('simple.libraries.missing_title')}>{t('simple.libraries.missing_text')}</EmptyState>;
          }
          return (
            <>
              <GlobalFigures spans={answer.spans} />
              {!!answer.users?.rows.length && <Viewers viewers={answer.users.rows} />}
              <RecentlyWatched id="simple-library-recent" plays={answer.recent.rows ?? []} />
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
      <ViewersWaiting />
      <RecentlyWatchedWaiting id="simple-library-recent" />
    </>
  );
}

/** The people who watch it most. */
function Viewers({ viewers }: { viewers: TopRow[] }) {
  return (
    <Box id="simple-user-stats" title={t('simple.profile.user_stats')} icon="users">
      <TileStats>
        {viewers.map((viewer) => (
          <TileStat
            key={viewer.id}
            picture={<Avatar id={viewer.id} name={viewer.name} size={80} hasImage={viewer.has_image} />}
            name={viewer.name}
            href={`/users/${viewer.id}`}
            figure={num(viewer.plays)}
            unit={playsUnit(viewer.plays)}
          />
        ))}
      </TileStats>
    </Box>
  );
}

/** Its header needs only its name; the list asks for its own plays. */
function LibraryHistory({ id }: { id: string }) {
  const { data, waiting } = useData((signal) => loadSpans(id, signal));
  const library = data?.library;
  useTitle(library?.name);
  return (
    <>
      <div>{(library || waiting) && <LibraryHead id={id} library={library} history />}</div>
      <div>
        <HistoryList
          id="simple-library-history"
          heading={<h2 className="simple-page-title">{t('simple.nav.history')}</h2>}
          fixed={{ library_id: id }}
        />
      </div>
    </>
  );
}
