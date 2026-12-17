// What is on screen moves into what comes next: a figure, a line, a chart given other data goes from what it shows to what
// it is to show, instead of being swapped for another. The movement is FinMotion's: its springs, the person's Motion
// choice, and none of it under reduced motion.

import { useLayoutEffect, useRef, useState } from 'react';
import { follower, still, type SpringName, type Stop } from '@/finmotion/motion';

export const lerp = (from: number, to: number, p: number) => from + (to - from) * p;
export const clamp = (value: number, low = 0, high = 1) => Math.max(low, Math.min(high, value));

/** Calls `paint` from 0 to 1 on a spring, and once more at exactly 1. Where nothing may move it is called at 1 alone. */
export function morph(paint: (p: number) => void, name: SpringName = 'glide'): Stop {
  if (still() || document.hidden) { paint(1); return () => {}; }
  // In hundredths: a follower rests within 0.01 of its goal, which of a whole is a step one can see.
  const chase = follower({ p: 0 }, ({ p }) => paint(p / 100), name);
  paint(0);
  chase.to({ p: 100 });
  return () => chase.stop();
}

/** `value`, but the very same one as before while it says the same: what is worked out anew at every drawing is no news. */
export function useSame<T>(value: T): T {
  const last = useRef(value);
  if (value !== last.current && JSON.stringify(value) !== JSON.stringify(last.current)) last.current = value;
  return last.current;
}

/** The way from what is shown to what is to be: what to show at `p`, from 0 to 1. Null when there is none, and the new one
 *  stands there at once. */
export type Way<T> = (from: T, to: T) => ((p: number) => T) | null;

/**
 * `target` as it is to be drawn at this moment: on its way there whenever it has become another. A new target met halfway
 * is gone to from there. The target must stay the same object while it is the same (`useMemo`, `useSame`).
 */
export function useMorph<T extends object>(target: T, way: Way<T>): T {
  const [shown, setShown] = useState(target);
  const now = useRef(target);

  // Before the browser paints, so the new data is never seen in its place first.
  useLayoutEffect(() => {
    if (now.current === target) return;
    const show = (value: T) => {
      now.current = value;
      setShown(value);
    };
    const at = way(now.current, target);
    if (at) return morph((p) => show(p === 1 ? target : at(p)));
    show(target);
  }, [target]);

  return shown;
}

/** Runs `move(before)` each time `value` (kept the same while it is, as above) has become another, before that is painted:
 *  for what the browser can animate by itself. */
export function useMove<T>(value: T, move: (before: T) => void): void {
  const last = useRef(value);
  useLayoutEffect(() => {
    if (last.current !== value) move(last.current);
    last.current = value;
  }, [value]);
}
