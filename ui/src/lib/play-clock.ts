// The clocks of what is playing. The server says now and then where each stream is; between two answers every playing
// clock moves here, one second a beat, so it runs the way a player's does.
//
// Clients report their position to Jellyfin only every ten seconds or so, so an answer is often a little *behind* what
// is already shown. Snapping to it would make the clock stutter backwards: the clock here is kept unless the server
// disagrees in a way that means something. Pure, so the rules are tested in node.

import type { Session } from './types';

/** The server may trail us by this much: that is just reporting lag. */
const BEHIND_OK_S = 15;
/** And lead us by this much: rounding and timing, not news. */
const AHEAD_OK_S = 3;

export interface PlayClock {
  /** The stream as the server last told of it. */
  session: Session;
  /** Where in the title it is shown to be, in whole seconds. */
  position: number;
  /** Where the next beat puts it, when that is not a second further on. */
  next: number | null;
}

/** Everything about a stream but the numbers that change all the time: while this is the same, the same thing is playing. */
const tellingOf = ({ position_s: _, watched_s: __, transcode, ...rest }: Session) =>
  JSON.stringify([rest, transcode && { ...transcode, progress: 0 }]);

const within = (session: Session, position: number) => (session.runtime_s ? Math.min(position, session.runtime_s) : position);

/** The clocks after an answer from the server. */
export function answered(clocks: readonly PlayClock[], sessions: readonly Session[]): PlayClock[] {
  const known = new Map(clocks.map((clock) => [clock.session.key, clock]));
  return sessions.map((session) => {
    const server = within(session, Math.floor(session.position_s ?? 0));
    const was = known.get(session.key);
    // Somebody started, paused or changed quality; or sits paused, with no beat to wait for: shown as it is, at once.
    if (!was || session.is_paused || tellingOf(was.session) !== tellingOf(session)) return { session, position: server, next: null };

    const ahead = server - (was.next ?? was.position);
    if (ahead <= AHEAD_OK_S && -ahead <= BEHIND_OK_S) return { ...was, session };
    // A skip, or real drift (a background tab the browser slowed down). It waits for the beat, so that the number
    // only ever changes in time with the others.
    return { session, position: was.position, next: server };
  });
}

/** The clocks one second later. The very same ones when none of them runs. */
export function beat(clocks: PlayClock[]): PlayClock[] {
  if (clocks.every((clock) => clock.session.is_paused)) return clocks;
  return clocks.map((clock) => {
    if (clock.session.is_paused) return clock;
    return { ...clock, position: within(clock.session, clock.next ?? clock.position + 1), next: null };
  });
}

/** The streams as they are to be shown: each where its clock is. */
export const shownAt = (clocks: readonly PlayClock[]): Session[] =>
  clocks.map(({ session, position }) => ({ ...session, position_s: position }));
