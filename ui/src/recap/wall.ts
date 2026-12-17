// The wall of posters the countdown flies through: what hangs where, and which of them can be lit.

import type { PlayedYear } from './types';

const COLUMNS = 7, ROWS = 5;
const PLACES = Array.from({ length: COLUMNS * ROWS }, (_, i) => i);
const rowOf = (place: number) => Math.floor(place / COLUMNS);
const columnOf = (place: number) => place % COLUMNS;

interface Screen { width: number; height: number }

/** The places a poster can be lit in: inside the wall's outer ring, and on this screen. A narrow one shows the three middle
 *  columns, a phone on its side only the upper rows. */
export function placesSeen({ width, height }: Screen): number[] {
  const side = width < 700 ? 2 : 1, below = height < 500 ? 2 : 1;
  return PLACES.filter((place) => {
    const row = rowOf(place), column = columnOf(place);
    return row >= 1 && row < ROWS - below && column >= side && column < COLUMNS - side;
  });
}

/** How much further back than on a wide screen the wall hangs (--far), so that every poster which can be lit is whole on
 *  this one, through the camera's drift and its own lift; measured: what is lit spans 490 px over three columns, 810 over
 *  five. The tilt sinks a wall further back, so an upright screen has it higher by as much (--lift). */
export function hangs({ width, height }: Screen) {
  const low = height < 500, far = Math.max(low ? 1.1 : 1, (width < 700 ? 575 : 900) / width);
  return { '--far': far.toFixed(3), '--lift': low ? '0%' : `${(22 * (far - 1)).toFixed(1)}%` };
}

export interface Wall {
  /** Where the show's own poster hangs. */
  pick: number;
  /** A title's id in each place. */
  posters: (string | null)[];
  /** Places that can be lit as if one of them were it. */
  tempting: number[];
}

/** The wall for one show of the countdown. Its own poster hangs in any of the places seen, another one each time, by one
 *  rule for every rank: a place kept for the year's #1 (it was the middle once) tells it before the light does. And no
 *  other poster of the top three is on it: the #3 wall must not give away #1. */
export function hangWall(play: Pick<PlayedYear, 'shows' | 'wall'>, rank: number, poster: string | null, screen: Screen): Wall {
  const seen = placesSeen(screen), pick = seen[Math.floor(Math.random() * seen.length)]!;
  const top = new Set(play.shows.slice(0, 3).map((show) => show.image_item_id));
  const others = play.wall.filter((id) => !top.has(id));
  const crowd = others.length ? others : [poster];
  return {
    pick,
    posters: PLACES.map((place) => (place === pick ? poster : crowd[(place * 7 + rank * 3) % crowd.length]!)),
    tempting: seen.filter((place) => place !== pick),
  };
}

/** How far a place is from another, in posters. */
export const apart = (a: number, b: number) => Math.hypot(rowOf(a) - rowOf(b), columnOf(a) - columnOf(b));
