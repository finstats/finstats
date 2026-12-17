// The all-time part of a profile: streaks of days, and how far somebody is through each show. One segment per episode
// that is a file on the server; on one's own profile an episode, a season or a show can be marked as seen by hand.

import { type ReactNode, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Chip } from '@/components/ui/chip';
import { EmptyState } from '@/components/ui/empty';
import { ErrorState } from '@/components/ui/error';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Segmented } from '@/components/ui/segmented';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { Poster } from '@/components/media';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { useData, type View } from '@/lib/data';
import { num, parseDay, pct } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

interface Episode {
  id: string;
  name: string;
  season: number;
  episode_number?: number | null;
  state: 'seen' | 'started' | 'unseen';
  /** How it is known to be seen: a play, Jellyfin's own flag, or a mark made here. */
  source?: string | null;
}
interface Season { season_number: number; seen: number; total: number; episodes: Omit<Episode, 'season'>[] }
interface Show {
  id: string;
  name: string;
  image_item_id?: string | null;
  removed?: boolean;
  seen: number;
  total: number;
  last_played_at?: Stamp | null;
  seasons: Season[];
}
interface Streak { days: number; from: string; to: string }
interface Streaks {
  longest?: Streak | null;
  /** The one still going on. */
  current?: { days?: number; since: string; includes_today?: boolean } | null;
  /** Days with at least one play. */
  active_days?: number;
}
interface Progress {
  streaks?: Streaks | null;
  shows?: Show[];
  /** It is one's own, so episodes can be marked. */
  editable?: boolean;
}

/** Loaded once for both parts below, which stand apart on the profile. They cover all time, whatever its range. */
export const useShowProgress = (userId: string): View<Progress> =>
  useData((signal) => api.get(`/users/${encodeURIComponent(userId)}/shows`, null, { signal }));

// ---------------------------------------------------------------- streaks

export function StreaksRow({ view: { data, error } }: { view: View<Progress> }) {
  return (
    <div className="profile-alltime">
      {!data && !error && <SkeletonTiles three count={3} />}
      {data?.streaks && <StreakTiles {...data.streaks} />}
    </div>
  );
}

const dayLabel = (day: string, year?: 'numeric') =>
  parseDay(day).toLocaleDateString(lang(), { day: 'numeric', month: 'short', year });

function StreakTiles({ longest, current, active_days }: Streaks) {
  return (
    <StatTiles three>
      <StatTile
        label={t('pages.showprogress.longest_streak')}
        value={longest ? t('pages.showprogress.days', { count: longest.days }) : '–'}
        hint={longest ? spanOf(longest) : t('pages.showprogress.no_plays_yet')}
      />
      <StatTile
        label={t('pages.showprogress.current_streak')}
        value={current?.days ? t('pages.showprogress.days', { count: current.days }) : '–'}
        hint={currentHint(current)}
      />
      <StatTile
        label={t('pages.showprogress.days_with_play')}
        value={num(active_days)}
        hint={t('pages.showprogress.all_time')}
      />
    </StatTiles>
  );
}

const spanOf = ({ days, from, to }: Streak) =>
  (days > 1 ? `${dayLabel(from)} – ${dayLabel(to, 'numeric')}` : dayLabel(from, 'numeric'));

function currentHint(current: Streaks['current']): string {
  if (!current?.days) return t('pages.showprogress.nothing_today');
  const day = dayLabel(current.since);
  return current.includes_today ? t('pages.showprogress.since', { day }) : t('pages.showprogress.since_keep', { day });
}

// ---------------------------------------------------------------- the shows

export function ShowsCard({ view: { data, error, reload } }: { view: View<Progress> }) {
  return (
    <div className="profile-shows">
      {!data && !error && <SkeletonCard rows={4} />}
      {error && <ErrorState error={error} onRetry={reload} />}
      {data && <Shows shows={data.shows ?? []} editable={!!data.editable} onChanged={reload} />}
    </div>
  );
}

const FEW = 6;
type Tab = 'progress' | 'finished' | 'all';

/** The shows each tab lists: nearest the end first while under way, the latest first once finished. */
function sorted(shows: Show[]): Record<Tab, Show[]> {
  const share = (show: Show) => (show.total ? show.seen / show.total : 0);
  const latest = (a: Show, b: Show) => (b.last_played_at || 0) - (a.last_played_at || 0);
  const progress = shows.filter((show) => show.seen < show.total).sort((a, b) => share(b) - share(a) || latest(a, b));
  const finished = shows.filter((show) => show.total > 0 && show.seen >= show.total).sort(latest);
  return { progress, finished, all: [...progress, ...finished] };
}

interface ShowsProps { shows: Show[]; editable: boolean; onChanged: () => Promise<void> }

function Shows({ shows, editable, onChanged }: ShowsProps) {
  const [tab, setTab] = useState<Tab>('progress');
  const [whole, setWhole] = useState(false);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [problem, setProblem] = useState('');

  const tabs = sorted(shows);
  const list = tabs[tab];
  const toggle = (id: string) => {
    const next = new Set(open);
    if (!next.delete(id)) next.add(id);
    setOpen(next);
  };

  async function mark(episodes: string[], seen: boolean) {
    setProblem('');
    try {
      await api.post('/me/seen', { item_ids: episodes, seen });
      await onChanged();
    } catch (e) {
      setProblem(t('pages.showprogress.couldnt_save', { error: (e as Error).message }));
    }
  }

  const tabChoice = (
    <Segmented
      label={t('pages.showprogress.which_shows')}
      value={tab}
      options={[
        { value: 'progress', label: t('pages.showprogress.in_progress_n', { count: tabs.progress.length }) },
        { value: 'finished', label: t('pages.showprogress.finished_n', { count: tabs.finished.length }) },
        { value: 'all', label: t('pages.showprogress.all') },
      ]}
      onChange={(next) => { setTab(next); setWhole(false); }}
    />
  );
  return (
    <Card
      title={t('pages.showprogress.shows')}
      sub={t('pages.showprogress.shows_sub')}
      actions={shows.length > 0 && tabChoice}
    >
      {list.length > 0 ? (
        <ul className="show-list">
          {list.slice(0, whole ? undefined : FEW).map((show) => (
            <ShowRow
              key={show.id}
              show={show}
              open={open.has(show.id)}
              onToggle={() => toggle(show.id)}
              onMark={editable ? mark : undefined}
            />
          ))}
        </ul>
      ) : <NoShows none={!shows.length} tab={tab} />}
      {!whole && list.length > FEW && (
        <Button variant="ghost" className="show-more" onClick={() => setWhole(true)}>
          {t('pages.showprogress.show_all', { count: list.length })}
        </Button>
      )}
      <div>{problem && <InlineError id="seen-err">{problem}</InlineError>}</div>
    </Card>
  );
}

function NoShows({ none, tab }: { none: boolean; tab: Tab }) {
  if (none) {
    return (
      <EmptyState title={t('pages.showprogress.no_shows')}>
        {t('pages.showprogress.no_shows_sub')}
      </EmptyState>
    );
  }
  return (
    <EmptyState
      title={tab === 'finished' ? t('pages.showprogress.no_finished') : t('pages.showprogress.nothing_in_progress')}
    />
  );
}

/** Marks episodes as seen by hand, or takes such marks away. */
type Mark = (episodes: string[], seen: boolean) => Promise<void>;

interface ShowRowProps {
  show: Show;
  /** Its seasons are shown one by one. */
  open: boolean;
  onToggle: () => void;
  /** Left out on somebody else's profile. */
  onMark?: Mark;
}

function ShowRow({ show, open, onToggle, onMark }: ShowRowProps) {
  const episodes = show.seasons.flatMap(episodesOf);
  return (
    <li className={cn('show-row', open && 'is-open', show.seen >= show.total && 'is-done')}>
      <ShowPoster show={show} />
      <div className="show-main">
        <button type="button" className="show-head" aria-expanded={open} onClick={onToggle}>
          <span className="show-name">
            {show.name}
            {show.removed && <Chip>{t('pages.showprogress.not_in_library')}</Chip>}
          </span>
          <span className="show-count mono">{`${num(show.seen)}/${num(show.total)}`}</span>
          <span className="show-pct mono">{shareOf(show)}</span>
          <Icon name="chevronRight" size={14} className="show-chev" />
        </button>
        {!open && <EpisodeBar episodes={episodes} />}
        {open && (
          <div className="show-seasons">
            {show.seasons.map((season) => <SeasonRow key={season.season_number} season={season} onMark={onMark} />)}
            {onMark && (
              <div className="season-foot">
                <MarkButton episodes={episodes} onMark={onMark}>{t('pages.showprogress.mark_show')}</MarkButton>
                <span className="fui-field__help">{t('pages.showprogress.marks_help')}</span>
              </div>
            )}
          </div>
        )}
      </div>
    </li>
  );
}

const episodesOf = ({ season_number, episodes }: Season): Episode[] =>
  episodes.map((episode) => ({ ...episode, season: season_number }));
const shareOf = ({ seen, total }: { seen: number; total: number }) => pct(total ? seen / total : 0);

function ShowPoster({ show }: { show: Show }) {
  if (show.removed) {
    return (
      <span className="fui-poster fui-poster--sm fui-poster--placeholder" aria-hidden="true">
        <Icon name="tv" size={16} />
      </span>
    );
  }
  return (
    <a href={`/items/${show.id}`} tabIndex={-1} aria-hidden="true">
      <Poster id={show.image_item_id} name={show.name} width={160} size="sm" />
    </a>
  );
}

function SeasonRow({ season, onMark }: { season: Season; onMark?: Mark }) {
  const episodes = episodesOf(season);
  return (
    <div className="season-row">
      <div className="season-head">
        <span className="season-name">
          {t('pages.showprogress.season_n', { number: String(season.season_number) })}
        </span>
        <span className="mono season-count">{`${num(season.seen)}/${num(season.total)} (${shareOf(season)})`}</span>
        {onMark && <MarkButton episodes={episodes} onMark={onMark}>{t('pages.showprogress.mark_season')}</MarkButton>}
      </div>
      <EpisodeBar episodes={episodes} onMark={onMark} />
    </div>
  );
}

/** Marks every episode not seen yet; with none of those left, takes back the marks that were made by hand. */
function MarkButton({ episodes, onMark, children }: { episodes: Episode[]; onMark: Mark; children: ReactNode }) {
  const [busy, setBusy] = useState(false);
  const unseen = episodes.filter((episode) => episode.state !== 'seen');
  const byHand = episodes.filter((episode) => episode.source === 'manual');
  const marks = unseen.length > 0;
  if (!marks && !byHand.length) return null;

  async function press() {
    setBusy(true);
    await onMark((marks ? unseen : byHand).map((episode) => episode.id), marks);
    setBusy(false);
  }
  return (
    <Button variant="ghost" size="sm" busy={busy && t('common.working')} onClick={press}>
      {marks ? <><Icon name="check" size={13} />{children}</> : t('pages.showprogress.undo_marks')}
    </Button>
  );
}

/** A segment for each episode: a picture of how far it has come, or with `onMark` a button for each. */
function EpisodeBar({ episodes, onMark }: { episodes: Episode[]; onMark?: Mark }) {
  const seen = episodes.filter((episode) => episode.state === 'seen').length;
  return (
    <div
      className={cn('ep-bar', episodes.length > 120 && 'ep-bar-dense')}
      role={onMark ? 'group' : 'img'}
      aria-label={t('pages.showprogress.episodes_seen', { seen, count: episodes.length })}
    >
      {episodes.map((episode) => (onMark
        ? <EpisodeButton key={episode.id} episode={episode} onMark={onMark} />
        : <span key={episode.id} className={`ep ep-${episode.state}`} title={episodeWords(episode)} />))}
    </div>
  );
}

function EpisodeButton({ episode, onMark }: { episode: Episode; onMark: Mark }) {
  const seen = episode.state === 'seen';
  const locked = seen && episode.source !== 'manual';   // a real play cannot be taken back here
  const title = episodeWords(episode);
  const invitation = seen ? t('pages.showprogress.click_unmark', { title }) : t('pages.showprogress.click_mark', { title });
  return (
    <button
      type="button"
      className={`ep ep-${episode.state}`}
      title={locked ? title : invitation}
      aria-label={title}
      aria-pressed={seen}
      aria-disabled={locked || undefined}
      onClick={() => { if (!locked) void onMark([episode.id], !seen); }}
    />
  );
}

const SOURCES = ['played', 'jellyfin', 'manual'];
const two = (number: number | string) => String(number).padStart(2, '0');

/** "S01E04 · Re-entry · Seen (played)". */
function episodeWords({ season, episode_number, name, state, source }: Episode): string {
  const code = `S${two(season)}E${two(episode_number ?? '?')}`;
  if (state === 'started') return `${code} · ${name} · ${t('pages.showprogress.started')}`;
  if (state !== 'seen') return `${code} · ${name} · ${t('pages.showprogress.not_seen')}`;
  const known = !!source && SOURCES.includes(source);
  const how = known ? t(`pages.showprogress.source.${source}`) : t('pages.showprogress.seen');
  return `${code} · ${name} · ${t('pages.showprogress.seen_how', { how })}`;
}
