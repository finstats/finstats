// What the pages of one library, one person and one title share in Simple mode: a header with a picture, a name and its
// tabs, boxed sections with a title bar, the four global figures, and what was watched lately.

import type { ReactNode } from 'react';
import { Icon } from '@/components/ui/icon';
import { MediaCard } from '@/components/ui/media-card';
import { Shelf } from '@/components/ui/shelf';
import { Skeleton, SkeletonLine } from '@/components/ui/skeleton';
import { durationMeasure, type Measure, StatFigure, StatFigures } from '@/components/ui/stat-figure';
import { TileStat, TileStats } from '@/components/ui/tile-stat';
import { Poster } from '@/components/media';
import type { IconName } from '@/finui/icons';
import { num, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import type { Play } from '@/lib/types';

export interface Tab {
  label: string;
  href: string;
  current: boolean;
}

export interface TabsProps {
  tabs: Tab[];
  /** Their name for a screen reader. */
  label?: string;
  className?: string;
}

/** The views of one page, as links. */
export function Tabs({ tabs, label = t('simple.profile.views'), className = 'simple-tabs' }: TabsProps) {
  return (
    <nav className={className} aria-label={label}>
      {tabs.map((tab) => <a key={tab.href} href={tab.href} aria-current={tab.current ? 'page' : undefined}>{tab.label}</a>)}
    </nav>
  );
}

export interface ProfileHeadProps {
  /** 80 px square. Without it, and without a name, a bar stands where each will be. */
  picture?: ReactNode;
  name?: string;
  tabs: Tab[];
}

export function ProfileHead({ picture, name, tabs }: ProfileHeadProps) {
  return (
    <header className="simple-profile">
      <div className="simple-profile__picture">{picture ?? <Skeleton style={{ display: 'block', width: 80, height: 80 }} />}</div>
      <div>
        <h1 className="simple-profile__name">{name ?? <SkeletonLine width={200} height={18} />}</h1>
        <Tabs tabs={tabs} />
      </div>
    </header>
  );
}

export interface BoxProps {
  id: string;
  title: string;
  icon: IconName;
  children: ReactNode;
}

/** A boxed section with its title bar. */
export function Box({ id, title, icon, children }: BoxProps) {
  return (
    <section className="simple-box" id={id} aria-label={title}>
      <h2 className="simple-box__title"><Icon name={icon} size={20} />{title}</h2>
      <div className="simple-box__body">{children}</div>
    </section>
  );
}

// ---------------------------------------------------------------- figures

/** "play" or "plays", the small word after a number. */
export const playsUnit = (count: number | null | undefined) => t('simple.profile.unit.plays', { count: count ?? 0 });

const UNITS = {
  days: t('simple.profile.unit.days'),
  hrs: t('simple.profile.unit.hrs'),
  mins: t('simple.profile.unit.mins'),
};

/** "21 plays / 9 hrs 14 mins", as the measures of a figure. */
export function playsAndTime(plays: number | null | undefined, watched: number | null | undefined): Measure[] {
  return [
    [[num(plays || 0), playsUnit(plays)]],
    durationMeasure(watched ?? 0).map(([amount, unit]) => [amount, UNITS[unit]]),
  ];
}

// The spans `/api/stats/spans` answers, in its order: whole local days, or all time.
const SPANS = [
  { label: t('time.today'), waiting: measuresWaiting(1, ['hrs', 'mins']) },
  { label: t('range.7.long'), waiting: measuresWaiting(2, ['hrs', 'mins']) },
  { label: t('range.30.long'), waiting: measuresWaiting(2, ['days', 'hrs', 'mins']) },
  { label: t('range.0.long'), waiting: measuresWaiting(4, ['days', 'hrs', 'mins']) },
];

/** The same before the numbers are known, so that the line breaks where it will: a longer span is told in more units, and
 *  in longer numbers (`digits`, of the plays). */
export function measuresWaiting(digits: number, units: (keyof typeof UNITS)[]): Measure[] {
  const number = (width: number) => <SkeletonLine width={width} height={18} />;
  return [[[number(digits * 15), playsUnit(0)]], units.map((unit) => [number(30), UNITS[unit]])];
}

/** Plays and watch time today, in the last 7 and 30 days, and in all; without `spans`, the same with the numbers still
 *  on their way. */
export function GlobalFigures({ spans }: { spans?: { plays?: number; watch_s?: number }[] }) {
  return (
    <Box id="simple-global" title={t('simple.profile.global_stats')} icon="trendUp">
      <StatFigures>
        {SPANS.map(({ label, waiting }, i) => (
          <StatFigure key={label} label={label} measures={spans ? playsAndTime(spans[i]?.plays, spans[i]?.watch_s) : waiting} />
        ))}
      </StatFigures>
    </Box>
  );
}

// ---------------------------------------------------------------- what was watched lately

const MOST = 18;

/** Each title once, by its latest play: an episode stands for its show. */
function latestTitles(plays: Play[]): Play[] {
  const titles = new Map<string, Play>();
  for (const play of plays) {
    const title = play.series_id || play.item_id;
    if (!titles.has(title)) titles.set(title, play);
  }
  return [...titles.values()].slice(0, MOST);
}

export function RecentlyWatched({ id, plays }: { id: string; plays: Play[] }) {
  if (!plays.length) return null;
  return (
    <Box id={id} title={t('simple.profile.recently_watched')} icon="repeat">
      <Shelf label={t('simple.home.recently_watched')}>
        {latestTitles(plays).map((play) => {
          const name = play.series_name || play.item_name;
          return (
            <MediaCard
              key={play.id}
              href={play.item_exists === false ? null : `/items/${play.series_id || play.item_id}`}
              poster={<Poster id={play.image_item_id} name={name} width={240} size="grid" />}
              name={name}
              sub={relTime(play.ended_at)}
            />
          );
        })}
      </Shelf>
    </Box>
  );
}

/** The shelf before its titles are known. */
export function RecentlyWatchedWaiting({ id }: { id: string }) {
  return (
    <Box id={id} title={t('simple.profile.recently_watched')} icon="repeat">
      <ShelfWaiting label={t('simple.home.recently_watched')} />
    </Box>
  );
}

/** As many cards as a wide screen shows, each with a bar where its words will be. */
export function ShelfWaiting({ label }: { label: string }) {
  return (
    <Shelf label={label}>
      {Array.from({ length: 10 }, (_, i) => (
        <MediaCard
          key={i}
          poster={<Skeleton className="fui-poster fui-poster--grid" />}
          name={<SkeletonLine width="80%" height={8} />}
          sub={<SkeletonLine width="50%" height={7} />}
        />
      ))}
    </Shelf>
  );
}

/** The people who watched, before they are known; nothing where nobody may see them. */
export function ViewersWaiting() {
  if (!can('see_everyone')) return null;
  return <Box id="simple-user-stats" title={t('simple.profile.user_stats')} icon="users"><TilesWaiting /></Box>;
}

/** People or apps with how much they played, before they are known. */
export function TilesWaiting({ count = 6 }: { count?: number }) {
  return (
    <TileStats>
      {Array.from({ length: count }, (_, i) => (
        <TileStat
          key={i}
          picture={<Skeleton style={{ width: 80, height: 80, flex: 'none' }} />}
          name={<SkeletonLine width={90} height={9} />}
          figure={<SkeletonLine width={60} height={18} />}
        />
      ))}
    </TileStats>
  );
}
