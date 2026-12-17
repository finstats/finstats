// The story's running order: which scenes a year has, and what each of them stands in.

import type { ReactNode } from 'react';
import type { Mode, Theme } from './backdrop';
import { ActorScene } from './scenes/actor';
import { CountdownScene } from './scenes/countdown';
import { CrateScene } from './scenes/crate';
import { DiscoveriesScene } from './scenes/discoveries';
import { EraScene } from './scenes/era';
import { FirstScene } from './scenes/first';
import { GenresScene, genresOf } from './scenes/genres';
import { HoursScene } from './scenes/hours';
import { MachineInterlude, ShowsInterlude } from './scenes/interlude';
import { IntroScene } from './scenes/intro';
import { MonthScene } from './scenes/month';
import { type OutroProps, OutroScene } from './scenes/outro';
import { PackScene } from './scenes/pack';
import { PersonaScene } from './scenes/persona';
import { RecordsScene } from './scenes/records';
import { ActorListScene, ShowListScene } from './scenes/top-list';
import { YearsScene } from './scenes/years';
import type { Track } from './sound';
import { trackOf } from './stage';
import type { PlayedYear } from './types';
import type { Year } from './year';

export interface SlideSpec {
  /** Its name: app.css gives some slides a light of their own by it. */
  key: string;
  theme: Theme;
  mode: Mode;
  /** How lively the backdrop is, from 0 to 1. */
  energy?: number;
  /** What plays as it comes on: a title's theme, the pad (null), or what played before. */
  track: Track | null | 'keep';
  /** When to say how to go on, in ms; null when the scene says it itself. */
  hintAfter?: number | null;
  scene: ReactNode;
}

/** The slides of a year. One with nothing to say is left out. */
export function slidesOf({ recap, voice }: Year, outro: OutroProps): SlideSpec[] {
  const play = recap.play!, { records, persona } = recap;
  const past = play.past.filter((year) => year.show || year.movie);
  const anyRecord = records.biggest_binge || records.longest_play?.duration_s || records.most_rewatched;

  const slides: (SlideSpec | false | null | undefined)[] = [
    { key: 'intro', theme: 'green', mode: 'rings', energy: 0.5, track: null, scene: <IntroScene /> },
    !!records.first_play?.item_id && { key: 'first', theme: 'coral', mode: 'waves', track: null, scene: <FirstScene /> },
    { key: 'hours', theme: 'green', mode: 'waves', energy: 0.4, track: 'keep', scene: <HoursScene /> },
    recap.months.some((month) => month.watch_s > 0) && {
      key: 'month', theme: 'violet', mode: 'blobs', track: 'keep', scene: <MonthScene />,
    },
    !!play.era?.year && {
      key: 'era', theme: 'gold', mode: 'rings', track: trackOf(play.era.oldest) ?? 'keep', scene: <EraScene />,
    },
    genresOf(play).length >= 3 && { key: 'genres', theme: 'coral', mode: 'blobs', track: 'keep', scene: <GenresScene /> },
    !!persona?.key && voice.form !== 'server' && {
      key: 'persona', theme: 'violet', mode: 'rings', track: 'keep', scene: <PersonaScene />,
    },
    ...showSlides(play),
    play.movies.length >= 2 && { key: 'films', theme: 'violet', mode: 'waves', track: 'keep', scene: <CrateScene /> },
    ...actorSlides(play),
    play.new_shows.length > 0 && { key: 'new', theme: 'teal', mode: 'rings', track: 'keep', scene: <DiscoveriesScene /> },
    !!anyRecord && { key: 'records', theme: 'gold', mode: 'waves', track: 'keep', scene: <RecordsScene /> },
    past.length > 0 && {
      key: 'machine', theme: 'violet', mode: 'warp', energy: 0.8, track: null,
      scene: <MachineInterlude year={past[0]!.year} />,
    },
    past.length > 0 && {
      key: 'years', theme: 'violet', mode: 'warp', energy: 0.4, track: 'keep', scene: <YearsScene years={past} />,
    },
    { key: 'outro', theme: 'green', mode: 'rings', energy: 0.45, track: null, scene: <OutroScene {...outro} /> },
  ];
  return slides.filter((slide) => !!slide);
}

const SHOW_THEMES: Theme[] = ['green', 'teal', 'coral'];

/** The countdown of the top three, #1 last, then the whole list. */
function showSlides({ shows }: PlayedYear): SlideSpec[] {
  if (!shows.length) return [];
  const countdown = shows.slice(0, 3).map((show, i): SlideSpec => ({
    key: `show${i + 1}`,
    theme: SHOW_THEMES[i]!,
    mode: 'waves',
    energy: i === 0 ? 0.6 : 0.35,
    // Once its wall has waited and been dived into.
    hintAfter: i === 0 ? 22500 : 11500,
    track: i === 0 ? null : 'keep',
    scene: <CountdownScene rank={i + 1} show={show} />,
  }));
  return [
    { key: 'shows', theme: 'teal', mode: 'waves', track: null, scene: <ShowsInterlude /> },
    ...countdown.reverse(),
    { key: 'showlist', theme: 'green', mode: 'blobs', track: trackOf(shows[0]), scene: <ShowListScene shows={shows} /> },
  ];
}

/** The pack, the five actors in it, the year's own last, then the whole list. */
function actorSlides({ people }: PlayedYear): SlideSpec[] {
  if (!people.length) return [];
  const cards = people.slice(0, 5).map((actor, i): SlideSpec => ({
    key: `actor${i + 1}`,
    theme: i === 0 ? 'gold' : 'violet',
    mode: i === 0 ? 'rings' : 'blobs',
    energy: i === 0 ? 0.7 : 0.3,
    track: i === 0 ? null : 'keep',
    scene: <ActorScene rank={i + 1} actor={actor} />,
  }));
  return [
    {
      key: 'pack',
      theme: 'violet',
      mode: 'blobs',
      hintAfter: null,
      track: null,
      scene: <PackScene rank={cards.length} actor={people[cards.length - 1]!} />,
    },
    ...cards.reverse(),
    {
      key: 'actorlist',
      theme: 'violet',
      mode: 'blobs',
      track: trackOf(people[0]!.top_title) ?? 'keep',
      scene: <ActorListScene people={people} />,
    },
  ];
}
