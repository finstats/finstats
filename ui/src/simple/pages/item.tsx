// Simple mode's page of a title: where it sits (library, show, season), the title over its art with its poster, its facts
// (studio, aired, runtime, rating), its stars, overview, cast and genres; a show's seasons and every episode; how much it
// was watched and by whom; and its own history.

import { type MouseEvent, useRef } from 'react';
import { Breadcrumb, type BreadcrumbItem } from '@/components/ui/breadcrumb';
import { EmptyState } from '@/components/ui/empty';
import { MediaCard, MediaGrid } from '@/components/ui/media-card';
import { Skeleton, SkeletonLine } from '@/components/ui/skeleton';
import { type Measure, StatFigure, StatFigures } from '@/components/ui/stat-figure';
import { TileStat, TileStats } from '@/components/ui/tile-stat';
import { Avatar, Poster } from '@/components/media';
import { cn } from '@/finui/cn';
import { Picture } from '@/finui/picture';
import { api, type ApiError, imgItem } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { num, oneDecimal, relTime } from '@/lib/format';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { can } from '@/lib/state';
import { HistoryList } from '@/simple/history';
import { minutesText } from '@/simple/platform';
import { Box, measuresWaiting, playsAndTime, playsUnit, Tabs, ViewersWaiting } from '@/simple/profile';
import { stillMotion } from '@/finui/use-overlay';

interface Episode {
  id: string;
  name: string;
  episode_number?: number | null;
  plays?: number | null;
  runtime_s?: number | null;
}
interface Season { id: string; name: string; episodes: Episode[] }
interface Viewer { user_id: string; user_name: string; has_image?: boolean; plays: number }
interface ItemAnswer {
  item: any;
  people?: { name: string; kind?: string }[];
  seasons?: Season[];
  totals?: { plays?: number; watch_s?: number; users?: number; last_played_at?: number | null };
  watchers?: Viewer[];
}

const loadItem = (id: string, signal: AbortSignal): Promise<ItemAnswer> =>
  api.get(`/items/${encodeURIComponent(id)}`, { days: 0 }, { signal });
export const prefetchItem: Prefetch = ({ params, signal }) => [() => loadItem(params.id!, signal)];

/** An address of no title is said to be one, which is no failure to try again. */
const orNothing = (e: ApiError) => { if (e.status === 404) return null; throw e; };

export function ItemPage({ params, query }: PageProps) {
  const id = params.id!, history = query.get('tab') === 'history';
  const view = useData((signal) => loadItem(id, signal).catch(orNothing));
  const item = view.data?.item;
  useTitle(item?.name);
  return (
    <>
      <div>
        {item && <Hero item={item} people={view.data!.people ?? []} />}
        {view.waiting && <HeroWaiting />}
        {(item || view.waiting) && (
          <Tabs
            className="simple-tabs simple-tabs--page"
            tabs={[
              { label: t('simple.profile.tab_profile'), href: `/items/${id}`, current: !history },
              { label: t('simple.nav.history'), href: `/items/${id}?tab=history`, current: history },
            ]}
          />
        )}
      </div>
      <DataView view={view} skeleton={!history && <ProfileWaiting />}>
        {(answer) => {
          if (!answer?.item) return <EmptyState title={t('simple.item.missing_title')}>{t('simple.item.missing_text')}</EmptyState>;
          return history ? <ItemHistory item={answer.item} id={id} /> : <ItemProfile {...answer} />;
        }}
      </DataView>
    </>
  );
}

/** A show's history is its episodes'; anything else has plays of its own. */
function ItemHistory({ item, id }: { item: any; id: string }) {
  return (
    <HistoryList
      id="simple-item-history"
      heading={<h2 className="simple-page-title">{t('simple.nav.history')}</h2>}
      fixed={item.type === 'Series' ? { series_id: id } : { item_id: id }}
    />
  );
}

// ---------------------------------------------------------------- the title

/** The places above it: its library, and its show. */
function placeOf(item: any): BreadcrumbItem[] {
  const { library_id, library_name, series_id, series_name, type, name } = item;
  const places: BreadcrumbItem[] = [];
  if (library_id) places.push({ label: library_name || t('simple.item.library'), href: `/libraries/${library_id}` });
  if (series_id && type !== 'Series') places.push({ label: series_name || t('simple.item.show'), href: `/items/${series_id}` });
  return [...places, { label: name }];
}

function Hero({ item, people }: { item: any; people: { name: string; kind?: string }[] }) {
  const art = item.has_backdrop ? item.id : item.series_id;
  // An episode without a picture of its own wears its show's.
  const poster = item.type === 'Episode' && !item.has_image && item.series_id ? item.series_id : item.id;
  return (
    <>
      <div className="simple-crumbs"><Breadcrumb items={placeOf(item)} /></div>
      <section className="simple-hero">
        <Picture className="simple-hero__art" src={art && imgItem(art, 1280, 'backdrop')} />
        <div className="simple-hero__poster"><Poster id={poster} name={item.name} width={400} /></div>
        <div className="simple-hero__text">
          <h1 className="simple-hero__title">{item.name}</h1>
          <div className="simple-hero__facts">
            <Fact label={t('simple.item.studio')} value={item.studios?.[0]} />
            <Fact label={t('simple.item.aired')} value={item.year} />
            <Fact label={t('simple.item.runtime')} value={item.runtime_s && minutesText(item.runtime_s)} />
            <Fact label={t('simple.item.rated')} value={item.official_rating} />
            <Stars rating={item.community_rating} />
          </div>
          {item.overview && <p className="simple-hero__overview">{item.overview}</p>}
          <div className="simple-hero__lists">
            <Names
              title={t('simple.item.starring')}
              names={people.filter((person) => person.kind === 'Actor').slice(0, 6).map((person) => person.name)}
              className="simple-hero__cast"
            />
            <Names title={t('simple.item.genres')} names={item.genres ?? []} />
          </div>
        </div>
      </section>
    </>
  );
}

/** The title before it is known: its poster's room, which is what gives it its height. */
function HeroWaiting() {
  return (
    <>
      <div className="simple-crumbs"><Breadcrumb items={[{ label: <SkeletonLine width={220} height={8} /> }]} /></div>
      <section className="simple-hero">
        <div className="simple-hero__poster"><Skeleton className="fui-poster" /></div>
        <div className="simple-hero__text">
          <div className="simple-hero__title"><SkeletonLine width="40%" height={22} /></div>
          <div className="simple-hero__facts"><SkeletonLine width="55%" height={10} /></div>
        </div>
      </section>
    </>
  );
}

function Fact({ label, value }: { label: string; value: string | number | null | undefined }) {
  if (!value) return null;
  return <span className="simple-hero__fact"><span>{label}</span> <strong>{value}</strong></span>;
}

function Names({ title, names, className }: { title: string; names: string[]; className?: string }) {
  if (!names.length) return null;
  return (
    <div>
      <h2>{title}</h2>
      <ul className={className}>{names.map((name, i) => <li key={i}>{name}</li>)}</ul>
    </div>
  );
}

/** A rating out of ten, as five stars: whole, half or empty. */
function Stars({ rating }: { rating: number | null | undefined }) {
  if (rating == null) return null;
  const halves = Math.round(Math.max(0, Math.min(10, rating)));
  return (
    <span className="simple-stars" role="img" aria-label={t('simple.item.rated_aria', { rating: oneDecimal.format(rating / 2) })}>
      {[1, 2, 3, 4, 5].map((star) => (
        <span key={star} className={cn('simple-star', halves >= star * 2 && 'is-full', halves === star * 2 - 1 && 'is-half')}>★</span>
      ))}
    </span>
  );
}

// ---------------------------------------------------------------- what is in it, and how much it was watched

function ItemProfile({ seasons = [], totals = {}, watchers = [] }: ItemAnswer) {
  const { plays, watch_s, users = 0, last_played_at } = totals;
  return (
    <>
      {seasons.length > 0 && <Seasons seasons={seasons} />}
      <Figures
        watched={playsAndTime(plays, watch_s)}
        by={[[[num(users), t('simple.item.unit_people', { count: users })]]]}
        last={[[[relTime(last_played_at)]]]}
      />
      {can('see_everyone') && watchers.length > 0 && <Viewers viewers={watchers} />}
    </>
  );
}

/** What every title has under its hero, before it is known. */
function ProfileWaiting() {
  const soon: Measure[] = [[[<SkeletonLine width={110} height={18} />]]];
  return (
    <>
      <Figures watched={measuresWaiting(2, ['hrs', 'mins'])} by={soon} last={soon} />
      <ViewersWaiting />
    </>
  );
}

/** How much it was watched in all, by how many, and when last. */
function Figures({ watched, by, last }: Record<'watched' | 'by' | 'last', Measure[]>) {
  return (
    <Box id="simple-global" title={t('simple.profile.global_stats')} icon="trendUp">
      <StatFigures>
        <StatFigure label={t('range.0.long')} measures={watched} />
        {can('see_everyone') && <StatFigure label={t('simple.item.watched_by')} measures={by} />}
        <StatFigure label={t('simple.home.count.last_played')} measures={last} />
      </StatFigures>
    </Box>
  );
}

function Viewers({ viewers }: { viewers: Viewer[] }) {
  return (
    <Box id="simple-user-stats" title={t('simple.profile.user_stats')} icon="users">
      <TileStats>
        {viewers.map((viewer) => (
          <TileStat
            key={viewer.user_id}
            picture={<Avatar id={viewer.user_id} name={viewer.user_name} size={80} hasImage={viewer.has_image} />}
            name={viewer.user_name}
            href={`/users/${viewer.user_id}`}
            figure={num(viewer.plays)}
            unit={playsUnit(viewer.plays)}
          />
        ))}
      </TileStats>
    </Box>
  );
}


/** A show's seasons as posters, and every episode under them, with how often each was played. */
function Seasons({ seasons }: { seasons: Season[] }) {
  // By its place in the list, since a season may have no number.
  const lists = useRef<(HTMLDivElement | null)[]>([]);

  function goTo(event: MouseEvent, i: number) {
    event.preventDefault();   // a bare #fragment is a history entry, and the router opens the page again on popstate
    lists.current[i]?.scrollIntoView({ behavior: stillMotion() ? 'auto' : 'smooth', block: 'start' });
  }

  return (
    <>
      <Box id="simple-seasons" title={t('simple.item.season_list')} icon="layers">
        <MediaGrid>
          {seasons.map((season, i) => (
            <MediaCard
              key={season.id}
              href={`#season-${i}`}
              onClick={(event) => goTo(event, i)}
              poster={<Poster id={season.id} name={season.name} width={240} size="grid" />}
              name={season.name}
              sub={t('terms.episode', { count: season.episodes.length })}
            />
          ))}
        </MediaGrid>
      </Box>
      <Box id="simple-episode-box" title={t('simple.item.episode_list')} icon="tv">
        <div id="simple-episodes">
          {seasons.map((season, i) => (
            <div key={season.id} ref={(list) => { lists.current[i] = list; }} className="simple-season" id={`season-${i}`}>
              <h3>{season.name}</h3>
              <ol className="simple-season__list">
                {season.episodes.map((episode) => <EpisodeRow key={episode.id} episode={episode} />)}
              </ol>
            </div>
          ))}
        </div>
      </Box>
    </>
  );
}

function EpisodeRow({ episode }: { episode: Episode }) {
  return (
    <li className="simple-episode">
      <span className="simple-episode__n">{episode.episode_number}</span>
      <a href={`/items/${episode.id}`}>{episode.name}</a>
      <span className="simple-episode__plays">{!!episode.plays && t('terms.play', { count: episode.plays })}</span>
      <span className="simple-episode__runtime">{!!episode.runtime_s && minutesText(episode.runtime_s)}</span>
    </li>
  );
}
