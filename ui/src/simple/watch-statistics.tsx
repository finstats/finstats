// The watch statistics of Simple mode's home: ranked cards over the last N days, by play count or duration. A card with
// nothing to rank is left out.

import { type ReactNode, useState } from 'react';
import { Segmented } from '@/components/ui/segmented';
import { StatCard, type StatCardRow, StatCards } from '@/components/ui/stat-card';
import { Tile } from '@/components/ui/tile-stat';
import { Avatar, Poster } from '@/components/media';
import { api, imgItem, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { episodeCode, num, relTime } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { replaceQuery } from '@/lib/router';
import { can } from '@/lib/state';
import { store } from '@/lib/store';
import type { Insights, Play, TopRow } from '@/lib/types';
import { MEASURES, type Measure, readMeasure, saveMeasure } from './measure';
import { ClientTile, hoursMinutes, libraryIcon } from './platform';
import { Section } from './section';
import { SpanField } from './span-field';
import { StatCardWaiting } from './stat-card-waiting';

const ROWS = 5;
const DAYS_KEY = 'finstats.simpleDays';
const MOST_DAYS = 3650;

// ---------------------------------------------------------------- what they cover, and what they ask for

interface Scope { days: number; by: Measure }

/** The last N days and the measure: the address first, then this browser's last choice, then 30 days by play count. */
export function statsScope(query: URLSearchParams): Scope {
  const valid = (days: number) => Number.isInteger(days) && days >= 1 && days <= MOST_DAYS;
  return {
    days: [Number(query.get('days')), Number(store.get(DAYS_KEY))].find(valid) ?? 30,
    by: readMeasure(query),
  };
}

type Ranking = { rows?: TopRow[] } | null;
interface Stats {
  series: Ranking;
  popSeries: Ranking;
  movies: Ranking;
  popMovies: Ranking;
  music: Ranking;
  popMusic: Ranking;
  watched: { rows?: Play[] } | null;
  libraries: Ranking;
  users: Ranking;
  clients: Ranking;
  insights: Insights | null;
}

/** Every card, in one go. Shared with the prefetcher, so both ask for exactly the same addresses. */
export async function loadStats({ days, by }: Scope, signal: AbortSignal): Promise<Stats> {
  const top = (kind: string, sort = by === 'plays' ? 'plays' : undefined): Promise<Ranking> =>
    api.get('/stats/top', { days, kind, limit: ROWS, sort }, { signal });
  // Without see_everyone a person is every title's only viewer, so Most popular would say nothing; and the people are
  // theirs alone.
  const everyone = can('see_everyone');
  const popular = (kind: string) => (everyone ? top(kind, 'users') : null);

  const [series, popSeries, movies, popMovies, music, popMusic, watched, libraries, users, clients, insights] = await Promise.all([
    top('series'), popular('series'),
    top('movies'), popular('movies'),
    top('music'), popular('music'),
    api.get('/activity', { days, page: 1, per_page: ROWS, watched: 1 }, { signal }),
    top('libraries'), everyone ? top('users') : null, top('clients'),
    soft<Insights>(api.get('/stats/insights', { days, parts: 'concurrency' }, { signal })),
  ]);
  return { series, popSeries, movies, popMovies, music, popMusic, watched, libraries, users, clients, insights };
}

// ---------------------------------------------------------------- the section

export function WatchStatistics({ query }: { query: URLSearchParams }) {
  const [scope, setScope] = useState(() => statsScope(query));
  const { days, by } = scope;
  const view = useData((signal) => loadStats(scope, signal), [days, by]);

  function change(some: Partial<Scope>) {
    const next = { ...scope, ...some };
    setScope(next);
    replaceQuery({ days: next.days === 30 ? null : next.days, by: next.by === 'plays' ? null : next.by });
  }
  function rankBy(measure: Measure) {
    saveMeasure(measure);
    change({ by: measure });
  }
  function lookBack(span: number) {
    store.set(DAYS_KEY, String(span));
    change({ days: span });
  }

  const tools = (
    <>
      <Segmented label={t('simple.home.rank_by')} value={by} options={MEASURES} onChange={rankBy} />
      <SpanField
        id="simple-days"
        label={t('simple.home.days_aria')}
        value={days}
        max={MOST_DAYS}
        onChange={lookBack}
        sentence={(field) => tNode('simple.home.last_days', { field })}
      />
    </>
  );
  return (
    <Section id="simple-stats" title={t('simple.home.watch_statistics')} tools={tools}>
      <DataView view={view} skeleton={<CardsWaiting />}>
        {(stats) => <Cards stats={stats} by={by} />}
      </DataView>
    </Section>
  );
}

function Cards({ stats, by }: { stats: Stats; by: Measure }) {
  return (
    <StatCards>
      <TitlesCard id="watched-series" title={t('simple.home.card.watched_series')} ranking={stats.series} by={by} />
      <TitlesCard id="popular-series" title={t('simple.home.card.popular_series')} ranking={stats.popSeries} by="users" />
      <TitlesCard id="watched-movies" title={t('simple.home.card.watched_movies')} ranking={stats.movies} by={by} />
      <TitlesCard id="popular-movies" title={t('simple.home.card.popular_movies')} ranking={stats.popMovies} by="users" />
      <TitlesCard id="watched-music" title={t('simple.home.card.watched_music')} ranking={stats.music} by={by} />
      <TitlesCard id="popular-music" title={t('simple.home.card.popular_music')} ranking={stats.popMusic} by="users" />
      <RecentlyWatchedCard plays={stats.watched?.rows ?? []} />
      <RankedCard
        id="libraries"
        title={t('simple.home.card.libraries')}
        ranking={stats.libraries}
        by={by}
        href={(library) => `/libraries/${library.id}`}
        picture={(library) => <Tile icon={libraryIcon(library.sub)} size={64} />}
      />
      <RankedCard
        id="users"
        title={t('simple.home.card.users')}
        ranking={stats.users}
        by={by}
        href={(user) => `/users/${user.id}`}
        picture={(user) => <Avatar id={user.id} name={user.name} size={64} hasImage={user.has_image} />}
      />
      <RankedCard
        id="platforms"
        title={t('simple.home.card.platforms')}
        ranking={stats.clients}
        by={by}
        picture={(client) => <ClientTile client={client.name} size={64} />}
      />
      <PeakCard concurrency={stats.insights?.concurrency} />
    </StatCards>
  );
}

/** As many cards as there can be: those of titles, and then the libraries, the people, the apps and the peak. A server has
 *  few libraries, so theirs is as low as a card gets. */
function CardsWaiting() {
  const everyone = can('see_everyone');
  const titles = Array.from({ length: everyone ? 7 : 4 }, () => ROWS);
  const others = everyone ? [3, ROWS, ROWS, 4] : [3, ROWS, 4];
  return (
    <StatCards>
      {titles.map((rows, i) => <StatCardWaiting key={i} rows={rows} ranked picture="poster" />)}
      {others.map((rows, i) => <StatCardWaiting key={titles.length + i} rows={rows} ranked />)}
    </StatCards>
  );
}

// ---------------------------------------------------------------- the cards

const backdrop = (id: string | null | undefined) => (id ? imgItem(id, 960, 'backdrop') : null);

/** What a card ranks by: the measure chosen, or how many people watched it. */
type RankedBy = Measure | 'users';
const COLUMN: Record<RankedBy, string> = {
  plays: t('simple.home.col.plays'),
  duration: t('simple.home.col.duration'),
  users: t('simple.home.col.users'),
};
function figure(row: TopRow, by: RankedBy): string {
  return by === 'duration' ? hoursMinutes(row.watch_s) : num(row[by]);
}

interface RankedCardProps {
  id: string;
  title: string;
  ranking: Ranking;
  by: RankedBy;
  href?: (row: TopRow) => string | null;
  /** Of what leads it. */
  picture: (first: TopRow) => ReactNode;
  /** The address of the art behind the card. */
  art?: (first: TopRow) => string | null;
}

function RankedCard({ id, title, ranking, by, href, picture, art }: RankedCardProps) {
  const rows = ranking?.rows ?? [];
  const first = rows[0];
  if (!first) return null;
  return (
    <StatCard
      data-card={id}
      title={title}
      column={COLUMN[by]}
      art={art?.(first)}
      picture={picture(first)}
      rows={rows.slice(0, ROWS).map((row): StatCardRow => ({ href: href?.(row), name: row.name, value: figure(row, by) }))}
    />
  );
}

function TitlesCard(card: Pick<RankedCardProps, 'id' | 'title' | 'ranking' | 'by'>) {
  return (
    <RankedCard
      {...card}
      href={(title) => (title.id && title.item_exists !== false ? `/items/${title.id}` : null)}
      picture={(title) => <Poster id={title.image_item_id} name={title.name} width={200} />}
      art={(title) => (title.has_backdrop === false ? null : backdrop(title.image_item_id))}
    />
  );
}

function RecentlyWatchedCard({ plays }: { plays: Play[] }) {
  const latest = plays[0];
  if (!latest) return null;
  return (
    <StatCard
      data-card="recently-watched"
      title={t('simple.home.recently_watched')}
      art={backdrop(latest.image_item_id)}
      picture={<Poster id={latest.image_item_id} name={latest.series_name || latest.item_name} width={200} />}
      rows={plays.slice(0, ROWS).map((play) => ({
        href: play.item_exists === false ? null : `/items/${play.item_id}`,
        name: play.series_name ? `${play.series_name} ${episodeCode(play.season_number, play.episode_number)}`.trim() : play.item_name,
        sub: can('see_everyone') && play.user_name,
        value: relTime(play.ended_at),
      }))}
    />
  );
}

/** The most streams there were at once, and how they played. */
function PeakCard({ concurrency }: { concurrency: Insights['concurrency'] }) {
  if (!concurrency?.peak) return null;
  return (
    <StatCard
      data-card="concurrent"
      title={t('simple.home.peak.title')}
      ranked={false}
      picture={<Tile icon="layers" size={64} />}
      rows={[
        { name: t('simple.home.peak.streams'), value: num(concurrency.peak) },
        { name: t('simple.home.peak.transcodes'), value: num(concurrency.peak_transcodes) },
        { name: t('simple.home.peak.direct_streams'), value: num(concurrency.peak_direct_streams) },
        { name: t('simple.home.peak.direct_plays'), value: num(concurrency.peak_direct_plays) },
      ]}
    />
  );
}
