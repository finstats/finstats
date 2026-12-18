// What Sonarr and Radarr expect: shared by the Pipeline page, the dashboard row, the profile and the title page.

import type { ReactNode } from 'react';
import { notHere, typed } from '@/components/media';
import { Status } from '@/components/ui/badge';
import { Chip } from '@/components/ui/chip';
import { Icon } from '@/components/ui/icon';
import { Poster, type PosterProps } from '@/components/ui/poster';
import { type Title, WatchToggle } from '@/components/watchlist';
import { api, imgItem } from '@/lib/api';
import { clockTime, episodeCode, parseDay } from '@/lib/format';
import { lang, t } from '@/lib/i18n';

/** Where a title's picture is: in the library, or with the service that expects it. */
export interface ArrPoster { item_id?: string | null; service_id?: number; media_id?: number }

/** An episode or a film on its way, as `/api/upcoming` and `item.upcoming` say it. */
export interface UpcomingEntry {
  kind: 'episode' | 'movie';
  release: 'air' | 'cinema' | 'digital' | 'physical';
  /** A local day, YYYY-MM-DD. */
  day: string;
  /** When an episode airs; a film has only its day. */
  at: number | null;
  series_title: string | null;
  title: string;
  season?: number | null;
  episode?: number | null;
  finale?: 'season' | 'series' | 'midseason' | null;
  year?: number | null;
  tmdb_id?: string | number | null;
  tvdb_id?: string | number | null;
  has_file: boolean;
  /** The show or the film in the library. */
  item_id: string | null;
  poster?: ArrPoster | null;
  you_follow?: boolean;
  /** Only ever sent to those who may know. */
  follower_names?: string[];
}

export const RELEASE_LABEL: Record<string, string> = {
  air: t('upcoming.release.air'),
  cinema: t('upcoming.release.cinema'),
  digital: t('upcoming.release.digital'),
  physical: t('upcoming.release.physical'),
};
const FINALE_LABEL: Record<string, string> = {
  season: t('upcoming.finale.season'),
  series: t('upcoming.finale.series'),
  midseason: t('upcoming.finale.midseason'),
};

/** `/api/upcoming`. */
export interface Upcoming { days?: number; user_id?: string; entries: UpcomingEntry[] }

/** The same loader for the page, the cards and the prefetcher. */
export const loadUpcoming = ({ days = 14, userId = '', mine = false } = {}, signal?: AbortSignal): Promise<Upcoming> =>
  api.get('/upcoming', { days, user_id: userId, mine: mine ? 'true' : '' }, { signal });

// ---------------------------------------------------------------- in words

// An air time is a time of day to the minute; the seconds `timeOfDay` (lib/format) shows belong to a play's timeline.
const hourMinute = new Intl.DateTimeFormat(lang(), { hour: '2-digit', minute: '2-digit' });
const airTime = (at: number) => clockTime(new Date(at * 1000), hourMinute);

const DAY_MS = 86400e3;
const weekday = new Intl.DateTimeFormat(lang(), { weekday: 'long' });
const dayMonth = new Intl.DateTimeFormat(lang(), { weekday: 'short', day: 'numeric', month: 'short' });

/** Days from today to a local YYYY-MM-DD: 0 is today. */
export function daysAway(day: string): number {
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  return Math.round((parseDay(day).getTime() - today.getTime()) / DAY_MS);
}

/** "Today", "Tomorrow", "Friday", then "Fri 2 Oct". `day` is a local YYYY-MM-DD. */
export function dayName(day: string): string {
  const away = daysAway(day);
  if (away === 0) return t('time.today');
  if (away === 1) return t('time.tomorrow');
  return (away > 1 && away < 7 ? weekday : dayMonth).format(parseDay(day));
}

type Named = Pick<UpcomingEntry, 'title'> & { series_title?: string | null };
export const entryName = (entry: Named): string => entry.series_title || entry.title;

/** "S03E10 · Re-entry" for an episode, "Digital release" for a film. */
export function entryWhat(entry: UpcomingEntry): string {
  if (entry.kind !== 'episode') return RELEASE_LABEL[entry.release] || t('upcoming.release.other');
  const title = entry.title !== 'TBA' && entry.title;
  return [episodeCode(entry.season, entry.episode), title].filter(Boolean).join(' · ') || t('upcoming.new_episode');
}

export const entryHref = (entry: UpcomingEntry): string | null => (entry.item_id ? `/items/${entry.item_id}` : null);

const typeOf = (entry: UpcomingEntry) => (entry.kind === 'episode' ? 'Series' : 'Movie');

/** What a watchlist knows this entry's title by: the show or film in the library, else its ids. */
export function entryTitle(entry: UpcomingEntry): Title {
  if (entry.item_id) return { item_id: entry.item_id };
  return {
    kind: typeOf(entry),
    tmdb_id: entry.tmdb_id ?? null,
    tvdb_id: entry.tvdb_id ?? null,
    title: entryName(entry),
    year: entry.year ?? null,
  };
}

// ---------------------------------------------------------------- drawn

interface UpcomingPosterProps extends Pick<PosterProps, 'size' | 'className' | 'ring'> {
  /** An upcoming entry, or anything else with a title and a poster from Sonarr or Radarr (a request, a download). */
  entry: Named & { poster?: ArrPoster | null };
  width?: number;
}

/** A title in the library has its poster there; one that is still to come only Sonarr or Radarr can show (through FinStats). */
export function UpcomingPoster({ entry, width = 160, ...props }: UpcomingPosterProps) {
  const { item_id, service_id, media_id } = entry.poster ?? {};
  let src: string | null = null;
  if (item_id) src = imgItem(item_id, width);
  else if (service_id) src = `/api/img/arr/${service_id}/${media_id}?w=${width}`;
  return <Poster {...props} src={src} name={entryName(entry)} />;
}

interface AgendaOptions {
  /** Say who follows it. */
  people?: boolean;
  /** Offer the watchlist's toggle. */
  watch?: boolean;
}

/** One line of an agenda. */
export function EntryRow({ entry, people, watch }: AgendaOptions & { entry: UpcomingEntry }) {
  const href = entryHref(entry);
  const name = entryName(entry);
  const followers = (people && entry.follower_names) || [];

  return (
    <li className="up-row">
      <UpcomingPoster entry={entry} width={96} size="sm" />
      <div className="up-main">
        <div className="up-line">
          {href
            ? <a className="up-title" href={href} {...typed(typeOf(entry))}>{name}</a>
            : <span className="up-title" tabIndex={0} {...notHere(entryTitle(entry))}>{name}</span>}
          {entry.kind === 'movie' && entry.year && <span className="muted">{` (${entry.year})`}</span>}
        </div>
        <div className="up-what">{entryWhat(entry)}</div>
        <div className="up-tags">
          {entry.finale && <Chip>{FINALE_LABEL[entry.finale] || t('upcoming.finale.other')}</Chip>}
          {entry.has_file && <Status tone="good">{t('upcoming.already_here')}</Status>}
          {!href && <Chip title={t('upcoming.new_title')}>{t('upcoming.new')}</Chip>}
          {entry.you_follow && (
            <span className="fui-badge--status up-follow">
              <Icon name="heart" size={13} />
              {t('upcoming.you_watch')}
            </span>
          )}
          {followers.length > 0 && (
            <span className="up-people" title={followers.join(', ')}>
              <Icon name="users" size={13} />
              {firstOf(followers)}
            </span>
          )}
        </div>
      </div>
      {watch && <WatchToggle title={entryTitle(entry)} compact name={name} />}
      <div className="up-when mono">{entry.at ? airTime(entry.at) : ''}</div>
    </li>
  );
}

/** "alice, bob, carol", and from the fourth on "alice, bob +2". */
const firstOf = (names: string[]) =>
  names.length <= 3 ? names.join(', ') : `${names.slice(0, 2).join(', ')} +${names.length - 2}`;

/** Entries grouped under their day. */
export function Agenda({ entries, ...options }: AgendaOptions & { entries: UpcomingEntry[] }) {
  const days: { day: string; entries: UpcomingEntry[] }[] = [];
  for (const entry of entries) {
    if (days.at(-1)?.day !== entry.day) days.push({ day: entry.day, entries: [] });
    days.at(-1)!.entries.push(entry);
  }

  return (
    <div className="agenda">
      {days.map((d) => (
        <section key={d.day} className="agenda-day">
          <h3 className="agenda-head">
            {dayName(d.day)}
            <span className="agenda-count mono">{d.entries.length}</span>
          </h3>
          <ul className="up-list">
            {d.entries.map((entry) => <EntryRow key={entryKey(entry)} entry={entry} {...options} />)}
          </ul>
        </section>
      ))}
    </div>
  );
}

/** Tells two entries apart: a show has several episodes on a day, a film several releases. */
export const entryKey = ({ day, at, release, series_title, title, season, episode, item_id, tmdb_id, tvdb_id }: UpcomingEntry): string =>
  [day, at, release, series_title, title, season, episode, item_id, tmdb_id, tvdb_id].join('|');

/** A poster card for the dashboard row. */
export function EntryCard({ entry }: { entry: UpcomingEntry }) {
  const href = entryHref(entry);
  const inside: ReactNode = (
    <>
      <UpcomingPoster entry={entry} width={300} size="grid" ring />
      <span className="shelf-when">{entry.at ? `${dayName(entry.day)} · ${airTime(entry.at)}` : dayName(entry.day)}</span>
      <span className="shelf-name">{entryName(entry)}</span>
      <span className="shelf-sub">{entryWhat(entry)}</span>
      {entry.has_file && <span className="shelf-sub">{t('upcoming.already_here')}</span>}
    </>
  );

  if (href) return <a className="shelf-card" href={href} {...typed(typeOf(entry))}>{inside}</a>;
  return <span className="shelf-card" tabIndex={0} {...notHere(entryTitle(entry))}>{inside}</span>;
}
