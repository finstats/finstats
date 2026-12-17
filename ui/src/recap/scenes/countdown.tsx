import { memo, type ReactNode, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { dayMonth, monthName } from '@/recap/format';
import {
  Art, Big, Burst, Chip, Line, NameLink, Picture, Slide, type StoryApi, trackOf, useScene, useStory, Words,
} from '@/recap/stage';
import type { PlayedShow } from '@/recap/types';
import { apart, hangs, hangWall, type Wall } from '@/recap/wall';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { parseDay } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** The wall flies in, then waits. `glance`: light hops from poster to poster, quicker and quicker. `tempt`: it settles on
 *  one as if that were it. The year's show keeps the wall waiting three times as long, and is the one that tempts. */
type Wait = ['glance' | 'tempt', ms: number];
const FLY_IN_MS = 2700;
const WAITS: Wait[] = [['glance', 5000]];
const WAITS_FOR_FIRST: Wait[] = [['glance', 2600], ['tempt', 3000], ['glance', 3200], ['tempt', 3000], ['glance', 3200]];
const DIVE_MS = 1500;

type Light = { kind: 'glance' | 'tempt' | 'lit'; place: number } | null;
/** `dark`: the poster the slide shows is not there yet. `diving`: the camera is on its way into the one on the wall.
 *  `there`: the one has become the other. */
type Stage = 'dark' | 'diving' | 'there';

const random = <T,>(from: T[]): T => from[Math.floor(Math.random() * from.length)]!;

/** One of the three most watched shows, out of a wall of posters: at last its own lights up and the camera dives into it.
 *  The wall turns flat, the other posters fall away, and the poster comes forward until it is exactly where and as large as
 *  the one the slide shows, so the one becomes the other without a cut. */
export function CountdownScene({ rank, show }: { rank: number; show: PlayedShow }) {
  const { recap, voice } = useYear();
  const story = useStory();
  const [screen] = useState(() => ({ width: innerWidth, height: innerHeight }));
  const [wall] = useState(() => hangWall(recap.play!, rank, show.image_item_id ?? null, screen));
  const [light, setLight] = useState<Light>(null);
  const [stage, setStage] = useState<Stage>('dark');
  const [wallGone, setWallGone] = useState(false);
  const room = useRef<HTMLDivElement>(null), plane = useRef<HTMLDivElement>(null), cover = useRef<HTMLElement>(null);

  function land() {
    setStage('there');
    story.later(450, () => setWallGone(true));
    story.pulse(rank === 1 ? 1 : 0.8);
  }

  function dive(): Animation | undefined {
    story.music(trackOf(show));   // the theme comes in as the camera dives
    if (story.still) return void land();
    const from = getComputedStyle(plane.current!).transform;
    flushSync(() => setStage('diving'));
    const to = diveInto(plane.current!, room.current!, cover.current!, wall.pick);
    story.pulse(0.6);
    const dived = plane.current!.animate(
      [{ transform: from }, { transform: to }],
      { duration: DIVE_MS, easing: 'cubic-bezier(.7,0,.2,1)', fill: 'forwards' },
    );
    dived.finished.then(land, () => {});   // refused: the slide was left on the way
    return dived;
  }

  useScene(() => {
    let move: Animation | undefined;
    const lightIt = () => setLight({ kind: 'lit', place: wall.pick });
    if (story.still) {
      lightIt();
      return story.later(0, dive);
    }
    const over = keepWaiting(story, wall, rank === 1 ? WAITS_FOR_FIRST : WAITS, setLight);
    story.later(over, () => {
      lightIt();
      story.pulse(0.8);
      story.tick(2.6);
    });
    story.later(over + 1200, () => { move = dive(); });
    return () => move?.cancel();
  });

  const there = stage === 'there', dived = stage !== 'dark' && !story.still;
  return (
    <Slide className="st-center">
      <div ref={room} className={cn('st-wall', dived && 'is-diving', wallGone && 'is-landed')}>
        <div ref={plane} className="st-wall-plane" style={{ ...hangs(screen), animation: dived ? 'none' : undefined }}>
          {wall.posters.map((poster, place) => (
            <Tile
              key={place}
              poster={poster}
              pick={place === wall.pick}
              distance={apart(place, wall.pick)}
              light={light?.place === place ? light.kind : null}
            />
          ))}
        </div>
      </div>
      <div className={cn('st-split st-phase', stage === 'dark' && 'is-later', 'is-still st-masked', there && 'is-shown')}>
        <Art>
          <Burst told={there && rank === 1} />
          <div className="st-cover-wrap">
            <Picture ref={cover} id={show.image_item_id} width={480} className="st-cover" style={{ animation: 'none' }} />
          </div>
        </Art>
        <Words className={cn('st-hold', there && 'is-shown')}>
          <p className="st-rank st-in">#{rank}</p>
          <div className="st-group">
            <Big><NameLink href={`/items/${show.id}`}>{show.name || t('pages.recap.unknown_show')}</NameLink></Big>
            {show.sub && <Line>{show.sub}</Line>}
            <Line>{factOf(show, rank)}</Line>
            {rank === 1 && (
              <Chip icon="crown">{t(`pages.recap.play.show_of_year.${voice.form}`, { name: voice.who })}</Chip>
            )}
          </div>
        </Words>
      </div>
    </Slide>
  );
}

/** Plays the waits one after the other; answers when the last is over. */
function keepWaiting(story: StoryApi, wall: Wall, waits: Wait[], shine: (light: Light) => void): number {
  let last = -1;
  const glance = (left: number, of: number) => {
    if (left <= 0) return;
    last = random(wall.posters.map((_, place) => place).filter((place) => place !== wall.pick && place !== last));
    shine({ kind: 'glance', place: last });
    story.tick();
    const gap = Math.max(110, 560 - 430 * (1 - left / of));
    story.later(Math.min(gap, left), () => glance(left - gap, of));
  };
  const tempt = () => {
    last = random(wall.tempting);
    shine({ kind: 'tempt', place: last });
    story.pulse(0.45);
    story.tick(2.2);
  };

  let at = FLY_IN_MS;
  for (const [kind, ms] of waits) {
    story.later(at, kind === 'tempt' ? tempt : () => glance(ms, ms));
    at += ms;
  }
  return at;
}

/** app.css' perspective of the wall, in px: at depth z under it a thing looks this / (this - z) times its size. */
const PERSPECTIVE = 700;

/** Where the wall has to be for the poster at `place` to cover `cover`, size and all, said in the wall's own space: the wall
 *  moves so that the poster's own spot on it, not the wall's middle, lands there. */
function diveInto(plane: HTMLElement, room: HTMLElement, cover: HTMLElement, place: number): string {
  const poster = plane.children[place] as HTMLElement;
  const to = cover.getBoundingClientRect(), from = room.getBoundingClientRect();
  const scale = to.width / poster.offsetWidth, z = PERSPECTIVE - PERSPECTIVE / scale;
  const x = (to.left + to.width / 2 - (from.left + from.width / 2)) / scale
    - (poster.offsetLeft + poster.offsetWidth / 2 - plane.offsetWidth / 2);
  const y = (to.top + to.height / 2 - (from.top + from.height / 2)) / scale
    - (poster.offsetTop + poster.offsetHeight / 2 - plane.offsetHeight / 2);
  return `translate(-50%, -50%) translate3d(${x}px, ${y}px, ${z}px)`;
}

interface TileProps { poster: string | null; pick: boolean; distance: number; light: 'glance' | 'tempt' | 'lit' | null }

const Tile = memo(function Tile({ poster, pick, distance, light }: TileProps) {
  return (
    <div className={cn('st-tile', pick && 'is-pick', light && `is-${light}`)} style={{ '--dist': distance.toFixed(2) }}>
      <Picture id={poster} width={pick ? 480 : 160} className="st-tile-img" />
    </div>
  );
});

/** What there is to say about it. */
function factOf(show: PlayedShow, rank: number): ReactNode {
  const episodes = <strong>{t('terms.episode', { count: show.episodes ?? 0 })}</strong>;
  if (rank === 1 && show.first_day) {
    return tNode('pages.recap.play.cd_first', { day: <strong>{dayMonth(parseDay(show.first_day))}</strong>, episodes });
  }
  if (rank === 2 && show.weeks_in_a_row >= 2) {
    const weeks = <strong>{t('pages.recap.play.weeks_n', { count: show.weeks_in_a_row })}</strong>;
    return tNode('pages.recap.play.cd_weeks', { weeks });
  }
  if (rank > 1 && show.best_month) {
    const month = <strong>{monthName(new Date(2024, show.best_month - 1, 1))}</strong>;
    return tNode('pages.recap.play.cd_month', { episodes, month });
  }
  return <>{episodes}{t('pages.recap.full_stop')}</>;
}
