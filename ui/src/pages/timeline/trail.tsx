// The trail itself. A wide screen lays it out as a snake, left to right and then back; a phone gets one straight line.

import { type CSSProperties, useLayoutEffect, useRef, useState } from 'react';
import { Poster } from '@/components/media';
import { cn } from '@/finui/cn';
import { clockTime, dateTime, duration, durationExact } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

/** A film, some episodes of a season or tracks of an album, watched one after the other. */
export interface Stop {
  id: string;
  kind?: string;
  type: string;
  name: string;
  sub?: string | null;
  image_item_id?: string | null;
  from: Stamp;
  to: Stamp;
  watch_s: number;
  plays: number;
  titles: number;
  /** The episodes watched, where they follow each other. */
  episode_from?: number | null;
  episode_to?: number | null;
  /** It is still going on. */
  active?: boolean;
}

const COLUMN_MIN = 330;   // a stop of the snake is never narrower than this
const LINE_BELOW = 620;   // a trail narrower than this is a straight line
const MOST_COLUMNS = 4;

const columnsIn = (width: number) =>
  (width < LINE_BELOW ? 1 : Math.max(2, Math.min(MOST_COLUMNS, Math.floor(width / COLUMN_MIN))));

/** Stops in rows that run one way and then the other, as many to a row as there is room for. */
export function Trail({ stops, ended }: { stops: Stop[]; ended: boolean }) {
  const trail = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState(0);   // not before it has been measured

  useLayoutEffect(() => {
    const measure = () => { if (trail.current!.clientWidth) setColumns(columnsIn(trail.current!.clientWidth)); };
    measure();
    const watcher = new ResizeObserver(measure);
    watcher.observe(trail.current!);
    return () => watcher.disconnect();
  }, []);

  const cells = stops.map((stop, i) => {
    const month = monthOf(stop);
    const isNewMonth = i === 0 || month !== monthOf(stops[i - 1]!);
    return (
      <StopCell
        key={`${stop.id}:${stop.to}`}
        stop={stop}
        month={isNewMonth ? month : null}
        className={cn(i === 0 && 'is-first', ended && i === stops.length - 1 && 'is-last')}
      />
    );
  });

  return (
    <div
      ref={trail}
      className={cn('trail', columns === 1 && 'is-line')}
      role="list"
      style={{ '--cols': columns } as CSSProperties}
    >
      {inRows(cells, columns).map((row, i) => (
        <div key={i} className={cn('trail-row', columns > 1 && i % 2 === 1 && 'is-rev')} role="presentation">{row}</div>
      ))}
    </div>
  );
}

/** The cells so many to a row; no rows while that is not known. */
function inRows<Cell>(cells: Cell[], columns: number): Cell[][] {
  const rows = columns ? Math.ceil(cells.length / columns) : 0;
  return Array.from({ length: rows }, (_, row) => cells.slice(row * columns, (row + 1) * columns));
}

const TYPE_CLASS: Record<string, string> = { Movie: 'is-movie', Episode: 'is-episode', Audio: 'is-audio' };

function StopCell({ stop, month, className }: { stop: Stop; month: string | null; className: string }) {
  return (
    <div className={cn('stop', TYPE_CLASS[stop.type] ?? 'is-other', month && 'has-month', className)} role="listitem">
      {month ? <span className="stop-month">{month}</span> : <span className="stop-node" aria-hidden="true" />}
      <a className="stop-card" href={`/items/${stop.id}`}>
        <Poster id={stop.image_item_id} name={stop.name} width={160} size="md" />
        <span className="stop-text">
          <span className="stop-name">{stop.name}</span>
          {stop.sub && <span className="stop-sub">{stop.sub}</span>}
          <span className="stop-what">{whatWasWatched(stop)}</span>
          <span className="stop-when">
            <time dateTime={new Date(stop.to * 1000).toISOString()} title={`${dateTime(stop.from)} – ${dateTime(stop.to)}`}>
              {whenItWas(stop)}
            </time>
            {stop.active
              ? <span className="stop-now">{t('plays_table.playing_now')}</span>
              : <span className="stop-dur" title={durationExact(stop.watch_s)}>{duration(stop.watch_s)}</span>}
          </span>
        </span>
      </a>
    </div>
  );
}

// ---------------------------------------------------------------- in words

const monthYear = new Intl.DateTimeFormat(lang(), { month: 'short', year: 'numeric' });
const dayMonth = new Intl.DateTimeFormat(lang(), { day: 'numeric', month: 'short' });
const dayMonthYear = new Intl.DateTimeFormat(lang(), { day: 'numeric', month: 'short', year: 'numeric' });
const hourMinute = new Intl.DateTimeFormat(lang(), { hour: '2-digit', minute: '2-digit', hour12: false });

const monthOf = (stop: Stop) => monthYear.format(new Date(stop.to * 1000));

/** "Episodes 3–6", "4 episodes", "7 tracks", "Watched in 2 sittings". */
function whatWasWatched(stop: Stop): string | null {
  const plays = t('terms.play', { count: stop.plays });
  const again = stop.plays > stop.titles ? ` · ${plays}` : '';
  if (stop.kind === 'season') return episodesOf(stop) + again;
  if (stop.kind === 'album') return t('terms.track', { count: stop.titles }) + again;
  if (stop.type === 'Movie' && stop.plays > 1) return t('pages.timeline.movie_sittings', { count: stop.plays });
  if (stop.type === 'Movie') return t('pages.timeline.movie');
  return stop.plays > 1 ? plays : null;
}

function episodesOf({ titles, episode_from: from, episode_to: to }: Stop): string {
  if (from == null) return t('terms.episode', { count: titles });
  if (from === to) return t('pages.timeline.episode_n', { number: String(from) });
  return t('pages.timeline.episodes_range', { from: String(from), to: String(to) });
}

/** One day: "19 Sep, 21:04". Several: "17 Sep – 19 Sep". The year is said once it is not this one. */
function whenItWas(stop: Stop): string {
  const from = new Date(stop.from * 1000), to = new Date(stop.to * 1000);
  const day = to.getFullYear() === new Date().getFullYear() ? dayMonth : dayMonthYear;
  if (from.toDateString() === to.toDateString()) return `${day.format(from)}, ${clockTime(from, hourMinute)}`;
  const start = from.getFullYear() === to.getFullYear() ? dayMonth : dayMonthYear;
  return `${start.format(from)} – ${day.format(to)}`;
}
