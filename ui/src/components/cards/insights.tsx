// What `/api/stats/insights` adds: a quiet row of figures, the genres, and the sign-ins that failed.

import { type ReactNode, useState } from 'react';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Icon } from '@/components/ui/icon';
import { Segmented } from '@/components/ui/segmented';
import { StatTiles } from '@/components/ui/stat-tile';
import { BucketList, RadarChart } from '@/components/charts';
import { RelTime } from '@/components/time';
import { bytes, dateTime, num, pct, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import { store } from '@/lib/store';
import type { Bucket, FailedLogin, Insights } from '@/lib/types';

interface FigureProps {
  label: string;
  value: ReactNode;
  /** The exact value, when pointed at. */
  title?: string;
  className?: string;
  /** A line under the value. */
  children?: ReactNode;
}

/** A figure on its own: no change, no chart. */
export function Figure({ label, value, title, className = '', children }: FigureProps) {
  return (
    <div className={`fui-stat-tile ${className}`.trim()}>
      <div className="fui-stat-tile__label">{label}</div>
      <div className="fui-stat-tile__value" title={title}>{value}</div>
      {/* A space keeps the line, so a tile with nothing to say is as tall as its neighbours. */}
      <div className="fui-stat-tile__foot"><span className="fui-stat-tile__vs">{children || ' '}</span></div>
    </div>
  );
}

/** The quieter second row of the dashboard's tiles; nothing when there is nothing to say. */
export function InsightTiles({ insights }: { insights: Insights | null | undefined }) {
  if (!insights) return null;
  const { concurrency, data_bytes, network } = insights;
  const plays = (network ?? []).reduce((sum, { plays }) => sum + (plays || 0), 0);
  const remote = network?.find(({ name }) => name === 'Remote')?.plays || 0;
  const tiles = {
    peak: concurrency?.peak != null,
    data: data_bytes != null,
    network: can('see_network') && plays > 0,
  };
  if (!tiles.peak && !tiles.data && !tiles.network) return null;

  return (
    <StatTiles quiet>
      {tiles.peak && (
        <Figure className="tile-quiet" label={t('widgets.insights.peak')} value={num(concurrency!.peak)}>
          <PeakNote {...concurrency} />
        </Figure>
      )}
      {tiles.data && (
        <Figure
          className="tile-quiet"
          label={t('widgets.insights.data_streamed')}
          value={bytes(data_bytes)}
          title={t('widgets.insights.bytes', { count: data_bytes })}
        >
          {t('widgets.insights.estimated')}
        </Figure>
      )}
      {tiles.network && (
        <Figure className="tile-quiet" label={t('widgets.insights.remote_plays')} value={pct(remote / plays)}>
          {t('widgets.insights.remote_of', { remote, count: plays })}
        </Figure>
      )}
    </StatTiles>
  );
}

function PeakNote({ peak_transcodes, peak_at }: NonNullable<Insights['concurrency']>) {
  if (peak_transcodes && peak_transcodes > 0) return t('widgets.insights.peak_transcodes', { count: peak_transcodes });
  return peak_at ? <span title={dateTime(peak_at)}>{relTime(peak_at)}</span> : ' ';
}

const GENRES_KEY = 'finstats.genresView';
type GenresView = 'list' | 'radar';

export interface GenresCardProps {
  genres: Bucket[] | null | undefined;
  sub?: string;
}

/** Genres as a ranked list (the actual numbers) or as a radar (the shape of somebody's taste); which one is remembered. */
export function GenresCard({ genres, sub = t('widgets.by_watch_time') }: GenresCardProps) {
  const [view, setView] = useState<GenresView>(() => (store.get(GENRES_KEY) === 'radar' ? 'radar' : 'list'));
  const choose = (value: GenresView) => {
    setView(value);
    store.set(GENRES_KEY, value);
  };
  const choice = (
    <Segmented
      label={t('widgets.genres.view')}
      value={view}
      options={[{ value: 'list', label: t('widgets.genres.list') }, { value: 'radar', label: t('widgets.genres.radar') }]}
      onChange={choose}
    />
  );
  const empty = t('widgets.genres.empty');
  return (
    <Card title={t('widgets.genres.title')} sub={sub} actions={choice}>
      <div className="genres-body">
        {view === 'radar'
          ? <RadarChart buckets={genres} ariaLabel={t('widgets.genres.aria')} empty={empty} />
          : <BucketList buckets={genres} empty={empty} />}
      </div>
    </Card>
  );
}

/** Who tried to sign in and failed; only for who may see the server, and only when somebody did. */
export function FailedLoginsCard({ logins }: { logins: FailedLogin[] | null | undefined }) {
  if (!can('see_server') || !logins?.length) return null;
  const log = (
    <Button variant="ghost" size="sm" href="/server/log">
      {t('widgets.failed_logins.server_log')}
      <Icon name="chevronRight" size={14} />
    </Button>
  );
  return (
    <Card title={t('widgets.failed_logins.title')} sub={t('widgets.failed_logins.sub')} actions={log}>
      <ul className="mini-list">
        {logins.map((login, i) => (
          <li key={i} className="mini-row">
            <Status tone="warning" />
            <span className="mini-main">
              {login.overview || t('widgets.failed_logins.one')}
              {login.user_name && <span className="muted"> · {login.user_name}</span>}
            </span>
            <RelTime at={login.date} className="mono muted mini-when" />
          </li>
        ))}
      </ul>
    </Card>
  );
}
