// The year's shows, films and tracks: the first of each large, the rest ranked beside it.

import { useState } from 'react';
import { Poster } from '@/components/media';
import { Accent, Chapter, orStop, Tail, TitleLink } from '@/recap/chapter';
import { hoursOf, pluralOf, rounded } from '@/recap/format';
import type { Title } from '@/recap/types';
import { useYear } from '@/recap/year';
import { imgItem } from '@/lib/api';
import { duration, durationExact, num } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const played = ({ plays }: Title) => t('terms.play', { count: plays ?? 0 });
const episodes = ({ episodes }: Title) => (episodes ? t('terms.episode', { count: episodes }) : null);

export function TopShows() {
  const { recap, voice } = useYear();
  const [first, ...rest] = recap.top_series;
  if (!first) return null;

  const hours = hoursOf(first.watch_s);
  const watched = <strong>{tNode(`pages.recap.hours.${pluralOf(hours)}`, { count: rounded(hours) })}</strong>;
  return (
    <Chapter
      id="shows"
      icon="tv"
      eyebrow={t('pages.recap.top_shows')}
      mark={t('pages.recap.shows_mark')}
      title={tNode(`pages.recap.shows_title.${voice.form}`, { name: voice.who, title: <Accent>{first.name}</Accent> })}
      lead={<>
        {first.episodes
          ? tNode('pages.recap.shows_lead_episodes', { hours: watched, episodes: <strong>{episodes(first)}</strong> })
          : tNode('pages.recap.shows_lead', { hours: watched })}
        <Tail>{t('pages.recap.shows_more')}</Tail>
      </>}
    >
      <div className="rc-top">
        <Feature
          title={first}
          facts={[
            [t('terms.watch_time'), duration(first.watch_s)],
            first.episodes ? [t('pages.recap.episodes_label'), num(first.episodes)] : null,
            [t('pages.recap.plays_label'), num(first.plays)],
          ]}
        />
        <RankedList titles={rest} start={2} note={episodes} />
      </div>
    </Chapter>
  );
}

export function TopMovies() {
  const { recap, voice } = useYear();
  const [first, ...rest] = recap.top_movies;
  if (!first) return null;

  const plays = first.plays ?? 0;
  return (
    <Chapter
      id="movies"
      icon="film"
      eyebrow={t('pages.recap.top_movies')}
      mark={t('pages.recap.movies_mark')}
      title={tNode(`pages.recap.movies_title.${voice.form}`, { name: voice.who, title: <Accent>{first.name}</Accent> })}
      lead={<>
        {tNode('pages.recap.movies_lead', { time: <strong>{duration(first.watch_s)}</strong> })}
        {orStop(plays > 1 && t(`pages.recap.movies_back.${voice.form}`, { name: voice.who, count: plays }))}
      </>}
    >
      <div className="rc-top">
        <Feature
          title={first}
          facts={[
            [t('terms.watch_time'), duration(first.watch_s)],
            [t('pages.recap.plays_label'), num(plays)],
          ]}
        />
        <RankedList titles={rest} start={2} note={played} />
      </div>
    </Chapter>
  );
}

export function TopTracks() {
  const { recap } = useYear();
  if (!recap.top_tracks.length) return null;
  return (
    <Chapter
      id="tracks"
      icon="volume"
      eyebrow={t('pages.recap.top_tracks')}
      mark={t('pages.recap.tracks_mark')}
      title={tNode('pages.recap.tracks_title', { repeat: <Accent>{t('pages.recap.repeat')}</Accent> })}
    >
      <RankedList titles={recap.top_tracks} start={1} note={played} />
    </Chapter>
  );
}

type Fact = [label: string, value: string] | null;

/** The first of a list: its poster bleeding large beside the type. */
function Feature({ title, facts }: { title: Title; facts: Fact[] }) {
  const [bleeds, setBleeds] = useState(!!title.image_item_id);
  return (
    <div className="rc-feature">
      {bleeds && (
        <img
          className="rc-bleed"
          src={imgItem(title.image_item_id!, 300)}
          alt=""
          aria-hidden="true"
          decoding="async"
          onError={() => setBleeds(false)}
        />
      )}
      <Poster id={title.image_item_id} name={title.name} width={480} className="rc-feature-poster" />
      <div className="rc-feature-text">
        <span className="rc-rank-big mono">#1</span>
        <h3 className="rc-feature-name"><TitleLink title={title} /></h3>
        {title.sub && <p className="rc-feature-sub">{title.sub}</p>}
        <dl className="rc-facts">
          {facts.filter((fact) => fact !== null).map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd className="mono">{value}</dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  );
}

function RankedList({ titles, start, note }: { titles: Title[]; start: number; note: (title: Title) => string | null }) {
  if (!titles.length) return null;
  return (
    <ol className="rc-ranked" start={start}>
      {titles.map((title, i) => (
        <li key={title.id ?? title.name} className="rc-ranked-row">
          <span className="rc-ranked-n mono">{start + i}</span>
          <Poster id={title.image_item_id} name={title.name} className="fui-poster--sm" />
          <div className="rc-ranked-main">
            <TitleLink title={title} className="rc-ranked-name" />
            <span className="rc-ranked-sub">{[title.sub, note(title)].filter(Boolean).join(' · ') || ' '}</span>
          </div>
          <span className="rc-ranked-val mono" title={durationExact(title.watch_s)}>{duration(title.watch_s)}</span>
        </li>
      ))}
    </ol>
  );
}
