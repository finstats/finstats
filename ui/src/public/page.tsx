// The published profile as it is drawn: the sections its owner published, with the same charts the app uses. No state, no
// lib/api, no router and no prefetch. The server has already filled in the link preview.

import type { ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { Button } from '@/components/ui/button';
import { Poster } from '@/components/ui/poster';
import { Tooltip } from '@/components/ui/tooltip';
import { Heatmap } from '@/components/charts/heatmap';
import { Logo } from '@/components/logo';
import { cn } from '@/finui/cn';
import { Picture } from '@/finui/picture';
import { duration, initials, num, parseDay } from '@/lib/format';
import { lang, t, tNode } from '@/lib/i18n';
import type { HeatmapData } from '@/lib/types';

// What `/api/public/{token}` answers: each section only when its owner published it.

interface Title {
  name: string;
  sub?: string | null;
  /** The id of its picture, where there is one. */
  image?: string | null;
  watch_s?: number;
}
interface Totals {
  watch_s: number;
  plays: number;
  movies: number;
  episodes: number;
  tracks?: number;
  top_series?: Title[];
  top_movies?: Title[];
  top_tracks?: Title[];
}
interface Habits {
  longest_streak_days: number;
  active_days: number;
  heatmap: HeatmapData;
  genres: { name: string; watch_s: number }[];
}
interface Recap {
  label: string;
  totals: { watch_s: number; plays: number; active_days: number };
  records: { longest_streak_days?: number };
  persona?: { title: string; line: string } | null;
}
interface Profile {
  name?: string | null;
  avatar?: boolean;
  totals?: Totals | null;
  habits?: Habits | null;
  recap?: Recap | null;
  /** The chapters there is a card of. */
  story?: string[];
  recent?: (Title & { day: string })[] | null;
}

const token = encodeURIComponent(location.pathname.split('/')[2] || '');
const API = `/api/public/${token}`, PAGE = `/u/${token}`;

export async function show(main: HTMLElement): Promise<void> {
  const draw = createRoot(main);
  try {
    // The language the page reads in, as the app's own requests say it: the persona comes back in it, not the browser's.
    const headers = { Accept: 'application/json', 'Accept-Language': lang(), 'X-FinStats-Language': lang() };
    const res = await fetch(API, { headers, credentials: 'omit' });
    if (!res.ok) throw new Error(String(res.status));
    const profile: Profile = await res.json();
    document.title = profile.name ? t('public_profile.doc_title', { name: profile.name }) : t('public_profile.default_name');
    draw.render(<><ProfilePage profile={profile} /><Tooltip /></>);
  } catch {
    document.title = t('not_found.page_title');
    draw.render(<Gone />);
  }
}

/** The same words whatever the reason is: never published, no longer, or no such link. */
function Gone() {
  return (
    <div className="pub-gone">
      <h1 className="fui-page-header__title">{t('public_profile.gone_title')}</h1>
      <p className="muted">{t('public_profile.gone_body')}</p>
    </div>
  );
}

function ProfilePage({ profile }: { profile: Profile }) {
  const { totals, habits, recap, story = [], recent } = profile;
  return (
    <>
      <Hero profile={profile} />
      {totals && <TotalsSection totals={totals} />}
      {habits && <HabitsSection habits={habits} />}
      {recap && <RecapSection recap={recap} story={story} />}
      {!!recent?.length && <RecentSection plays={recent} />}
      <footer className="pub-foot muted"><Logo size={18} /><span>{t('public_profile.made_with')}</span></footer>
    </>
  );
}

function Hero({ profile }: { profile: Profile }) {
  const name = profile.name || t('public_profile.default_name');
  return (
    <header className="pub-hero">
      {profile.avatar && (
        <span className="fui-avatar pub-avatar" aria-hidden="true"><Picture src={`${API}/avatar`} fallback={initials(name)} /></span>
      )}
      <div className="pub-hero-text">
        <h1 className="fui-page-header__title">{name}</h1>
        <p className="muted">{t('public_profile.hero')}</p>
      </div>
      {(profile.totals || profile.habits) && (
        <Button className="pub-card-link" href={`${PAGE}/card.png`} download="finstats-profile.png">
          {t('public_profile.download_card')}
        </Button>
      )}
    </header>
  );
}

// ---------------------------------------------------------------- what the sections are made of

function Section({ title, className, children }: { title: string; className: string; children: ReactNode }) {
  return (
    <section className={cn('fui-card pub-section', className)}>
      <div className="fui-card__head"><h2 className="fui-card__title">{title}</h2></div>
      <div className="fui-card__body">{children}</div>
    </section>
  );
}

function Tile({ label, value }: { label: string; value: string }) {
  return (
    <div className="fui-stat-tile">
      <span className="fui-stat-tile__label">{label}</span>
      <span className="fui-stat-tile__value">{value}</span>
    </div>
  );
}

const hours = (seconds: number) => num((seconds || 0) / 3600);
const days = (count: number) => t('public_profile.days', { count: count || 0 });
const posterOf = ({ image }: Title, width: number) => image && `${API}/img/${image}?w=${width}`;

// ---------------------------------------------------------------- what they watch

function TotalsSection({ totals }: { totals: Totals }) {
  return (
    <Section title={t('public_profile.what_they_watch')} className="pub-totals">
      <div className="fui-stat-tile__grid">
        <Tile label={t('public_profile.hours_watched')} value={hours(totals.watch_s)} />
        <Tile label={t('public_profile.plays')} value={num(totals.plays)} />
        <Tile label={t('public_profile.films')} value={num(totals.movies)} />
        <Tile label={t('public_profile.episodes')} value={num(totals.episodes)} />
        {!!totals.tracks && <Tile label={t('public_profile.songs')} value={num(totals.tracks)} />}
      </div>
      <TopTitles heading={t('public_profile.chapter.shows')} titles={totals.top_series} />
      <TopTitles heading={t('public_profile.chapter.films')} titles={totals.top_movies} />
      <TopTitles heading={t('public_profile.chapter.music')} titles={totals.top_tracks} />
    </Section>
  );
}

function TopTitles({ heading, titles }: { heading: string; titles: Title[] | undefined }) {
  if (!titles?.length) return null;
  return (
    <div className="pub-shelf-group">
      <h3 className="pub-sub">{heading}</h3>
      <ol className="pub-shelf">
        {titles.map((title, i) => (
          <li key={i} className="pub-title">
            <Poster src={posterOf(title, 160)} name={title.name} />
            <span className="pub-title-name">{title.name}</span>
            <span className="pub-title-sub muted">{[title.sub, duration(title.watch_s)].filter(Boolean).join(' · ')}</span>
          </li>
        ))}
      </ol>
    </div>
  );
}

// ---------------------------------------------------------------- when they watch

function HabitsSection({ habits }: { habits: Habits }) {
  return (
    <Section title={t('public_profile.when_they_watch')} className="pub-habits">
      <div className="fui-stat-tile__grid">
        <Tile label={t('public_profile.longest_streak')} value={days(habits.longest_streak_days)} />
        <Tile label={t('public_profile.days_with_something_on')} value={num(habits.active_days)} />
      </div>
      <Heatmap data={habits.heatmap} />
      {habits.genres.length > 0 && (
        <div className="pub-genres">
          <h3 className="pub-sub">{t('public_profile.chapter.genres')}</h3>
          <ul className="fui-chip__set">
            {habits.genres.map((genre) => (
              <li key={genre.name} className="fui-chip">{genre.name}<span className="muted">{duration(genre.watch_s)}</span></li>
            ))}
          </ul>
        </div>
      )}
    </Section>
  );
}

// ---------------------------------------------------------------- their year

/** What each card of the story is about: its alternative text, and the caption under it. */
const CHAPTERS = new Set(['year', 'numbers', 'shows', 'films', 'music', 'genres', 'persona', 'rhythm', 'days', 'records', 'together',
  'finished', 'asked', 'versus']);
const chapterName = (key: string) => (CHAPTERS.has(key) ? t(`public_profile.chapter.${key}`) : key);

function RecapSection({ recap, story }: { recap: Recap; story: string[] }) {
  const file = `finstats-${recap.label.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')}`;
  return (
    <Section title={t('public_profile.recap_title', { label: recap.label })} className="pub-recap">
      <p className="pub-year-line"><YearLine recap={recap} /></p>
      {recap.persona && (
        <p className="pub-persona"><strong>{recap.persona.title}</strong> <span className="muted">{recap.persona.line}</span></p>
      )}
      {story.length > 0 && <ol className="pub-story">{story.map((key) => <StoryCard key={key} chapter={key} file={file} />)}</ol>}
      <div className="pub-actions">
        {story.length > 0 && <Button href={`${PAGE}/recap.zip`} download={`${file}.zip`}>{t('public_profile.download_all')}</Button>}
        <Button className="pub-card-link" href={`${PAGE}/card.png?kind=recap`} download={`${file}.png`}>
          {t('public_profile.download_wide')}
        </Button>
      </div>
    </Section>
  );
}

/** "412 hours in 890 plays on 201 days, 14 of them in a row." */
function YearLine({ recap: { totals, records } }: { recap: Recap }) {
  const year = {
    hours: <strong>{hours(totals.watch_s)}</strong>,
    plays: t('terms.play', { count: totals.plays }),
    days: days(totals.active_days),
  };
  if (!records.longest_streak_days) return tNode('public_profile.year_line', year);
  return tNode('public_profile.year_line_streak', { ...year, streak: t('public_profile.streak', { count: records.longest_streak_days }) });
}

function StoryCard({ chapter: key, file }: { chapter: string; file: string }) {
  const card = `${PAGE}/recap/${key}`, chapter = chapterName(key);
  return (
    <li>
      <a href={card} target="_blank" rel="noopener" aria-label={t('public_profile.open_card', { chapter })}>
        <img src={card} alt={t('public_profile.card_alt', { chapter })} loading="lazy" decoding="async" width={1080} height={1920} />
      </a>
      <span className="pub-title-sub muted">
        {chapter} · <a href={card} download={`${file}-${key}.png`}>{t('public_profile.download')}</a>
      </span>
    </li>
  );
}

// ---------------------------------------------------------------- lately

const dayFormat = new Intl.DateTimeFormat(lang(), { day: 'numeric', month: 'short', year: 'numeric' });

function RecentSection({ plays }: { plays: (Title & { day: string })[] }) {
  return (
    <Section title={t('public_profile.lately')} className="pub-recent">
      <ol className="pub-recent-list">
        {plays.map((play, i) => (
          <li key={i}>
            <Poster src={posterOf(play, 64)} name={play.name} />
            <span className="pub-recent-text">
              <span className="pub-title-name">{play.name}</span>
              {play.sub && <span className="muted">{play.sub}</span>}
            </span>
            <time className="muted mono" dateTime={play.day}>{dayFormat.format(parseDay(play.day))}</time>
          </li>
        ))}
      </ol>
    </Section>
  );
}
