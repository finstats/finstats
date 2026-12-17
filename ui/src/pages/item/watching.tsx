// How a title is watched: where people stop, how many stay with a show, and what was played of each season.

import { Card, ChartCard } from '@/components/ui/card';
import { type Column, PlainTable } from '@/components/ui/data-table';
import { Icon } from '@/components/ui/icon';
import { RetentionChart, RetentionTable, SimpleColumns, SimpleColumnsTable } from '@/components/charts';
import { Nothing } from '@/components/nothing';
import { ShareBar } from '@/components/share-bar';
import { duration, episodeCode, languageName, num, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Episode, ItemDetail, Season } from './item';

/** Where plays of a film or an episode stopped, with the rewinds and the subtitles switched on along the same line. */
export function WhereTheyStop({ insights }: Pick<ItemDetail, 'insights'>) {
  if (!insights?.curve || insights.curve.length < 2) return null;
  const { plays, measured, estimated } = insights;
  const sub = [
    t('terms.play', { count: plays }),
    t('pages.item.stop_measured', { measured, estimated }),
    t('pages.item.stop_skips'),
  ];
  return (
    <ChartCard
      title={t('pages.item.where_people_stop')}
      sub={sub.join(' · ')}
      chart={<RetentionChart {...insights} />}
      table={<RetentionTable {...insights} />}
    />
  );
}

/** How many people started each episode of a show, in order. "Everyone quits after episode three" is people who never
 *  press play on episode four. Fewer than three played episodes have no shape. */
export function WhoKeepsWatching({ seasons }: Pick<ItemDetail, 'seasons'>) {
  const rows = (seasons ?? []).flatMap((season) => season.episodes
    .filter((episode) => episode.plays > 0 && episode.users != null)
    .map((episode) => {
      const label = episodeCode(episode.season_number ?? season.season_number, episode.episode_number);
      return { label, title: `${label} · ${episode.name}`, value: episode.users };
    }));
  if (rows.length < 3) return null;
  return (
    <ChartCard
      title={t('pages.item.who_keeps_watching')}
      sub={t('pages.item.who_keeps_watching_sub')}
      chart={(
        <SimpleColumns
          rows={rows}
          unit={(count) => t('pages.item.viewers_n', { count })}
          ariaLabel={t('pages.item.viewers_per_episode')}
        />
      )}
      table={<SimpleColumnsTable rows={rows} head={[t('pages.item.episode'), t('pages.item.viewers_head')]} />}
    />
  );
}

// ---------------------------------------------------------------- the seasons

export function SeasonsCard({ seasons }: Pick<ItemDetail, 'seasons'>) {
  if (!seasons?.length) return null;
  const episodes = seasons.flatMap((season) => season.episodes);
  // A column nothing is known for in any season is left out of them all.
  const known = {
    audio: episodes.some((episode) => episode.audio_languages?.length),
    finished: episodes.some((episode) => episode.finished != null),
  };
  return (
    <Card title={t('pages.item.seasons')} sub={t('pages.item.seasons_sub')}>
      <div className="seasons">
        {seasons.map((season, i) => (
          <SeasonFold
            key={season.season_number ?? `n${i}`}
            season={season}
            known={known}
            startsOpen={seasons.length === 1}
          />
        ))}
      </div>
    </Card>
  );
}

interface SeasonFoldProps { season: Season; known: { audio: boolean; finished: boolean }; startsOpen: boolean }

function SeasonFold({ season: { name, season_number, episodes }, known, startsOpen }: SeasonFoldProps) {
  const plays = episodes.reduce((sum, episode) => sum + (episode.plays || 0), 0);
  const most = Math.max(1, ...episodes.map((episode) => episode.plays || 0));
  return (
    <details className="season" open={startsOpen}>
      <summary>
        <Icon name="chevronRight" size={14} />
        <span className="season-name">{name || t('pages.item.season_n', { number: String(season_number) })}</span>
        <span className="season-meta mono">
          {t('pages.item.season_meta', { episodes: episodes.length, plays: t('terms.play', { count: plays }) })}
        </span>
      </summary>
      <PlainTable
        dense
        className="episodes"
        rows={episodes}
        rowKey={(episode) => episode.id}
        columns={[NUMBER, NAME, known.audio && AUDIO, share(most), PLAYS, known.finished && FINISHED, WATCH_TIME]}
      />
    </details>
  );
}

const NUMBER: Column<Episode> = {
  key: 'number',
  header: '#',
  className: 'mono muted ep-num',
  cell: (episode) => episode.episode_number ?? '–',
};
const NAME: Column<Episode> = {
  key: 'name',
  header: t('pages.item.episode'),
  cell: (episode) => <a href={`/items/${episode.id}`}>{episode.name}</a>,
};
const spoken = (episode: Episode) => (episode.audio_languages ?? []).map(languageName);
const AUDIO: Column<Episode> = {
  key: 'audio',
  header: t('pages.item.audio'),
  className: 'ep-langs',
  cellProps: (episode) => ({ title: spoken(episode).join(', ') }),
  cell: (episode) => spoken(episode).join(' · ') || <Nothing />,
};
/** Its plays beside those of the season's most played. */
const share = (most: number): Column<Episode> => ({
  key: 'share',
  header: <span className="sr-only">{t('pages.item.share')}</span>,
  sort: false,
  className: 'bucket-bar',
  cell: (episode) => <ShareBar share={episode.plays / most} />,
});
const PLAYS: Column<Episode> = {
  key: 'plays',
  header: t('pages.item.plays'),
  align: 'right',
  className: 'mono',
  cell: (episode) => (episode.plays ? num(episode.plays) : <span className="muted">0</span>),
};
const FINISHED: Column<Episode> = {
  key: 'finished',
  header: t('pages.item.finished'),
  align: 'right',
  className: 'mono',
  cellProps: ({ plays, finished }) => ({
    title: plays ? t('pages.item.finished_title', { finished, count: plays }) : undefined,
  }),
  cell: ({ plays, finished }) => (plays ? pct((finished ?? 0) / plays) : <Nothing />),
};
const WATCH_TIME: Column<Episode> = {
  key: 'watch',
  header: t('terms.watch_time'),
  align: 'right',
  className: 'mono',
  cell: (episode) => (episode.watch_s ? duration(episode.watch_s) : <Nothing />),
};
