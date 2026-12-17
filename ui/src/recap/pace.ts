// The story's pace: how much is drawn, by how well this device keeps up. Every device starts with everything. One that
// falls behind draws the backdrop, which is soft light whatever its size, at fewer pixels, and the cube and the card pack
// without their very finest ones. If that does not make it quicker (a screen held at 30 frames a second to save the
// battery, say), it goes back to everything, and after a second such try it stays there.

export interface Level {
  /** The backdrop's share of the window's pixels. */
  scale: number;
  /** The backdrop is drawn every so many frames. */
  every: number;
  /** The most pixels a point of the cube and the pack gets. */
  dpr: number;
}
const LEVELS: Level[] = [
  { scale: 0.5, every: 1, dpr: 2 },
  { scale: 0.34, every: 1, dpr: 1.5 },
  { scale: 0.22, every: 2, dpr: 1.25 },
];
const LOWEST = LEVELS.length - 1;

/** Frames looked at before judging. */
const LOOK = 36;
/** The middle one's time that is too slow: under some 45 a second. */
const SLOW_MS = 22;
/** How much quicker it has to get for the lower level to be worth it. */
const WORTH = 0.88;
/** Tries at a lower level that did not help, after which it is left alone. */
const TRIES = 2;
const KEY = 'finstats.recap.pace';

function kept(): number {
  try { return Math.max(0, Math.min(LOWEST, Math.trunc(Number(sessionStorage.getItem(KEY))) || 0)); } catch { return 0; }
}

export interface Pace {
  /** How much to draw now. */
  readonly now: Level;
  /** A slide being built, or a tab come back, says nothing of the device: looks away for a moment. */
  ease(): void;
  /** Told of every frame. */
  frame(now: number): void;
}

export function createPace(): Pace {
  let level = kept();
  let last = 0, restUntil = 0, failed = 0;
  let seen: number[] = [];
  /** The level a try began at, and how slow it was there. */
  let trial: { from: number; ms: number } | null = null;

  /** Back to where the try began. */
  const giveUp = () => {
    if (trial) level = trial.from;
    trial = null;
  };
  function keep() {
    trial = null;
    try { sessionStorage.setItem(KEY, String(level)); } catch { /* private mode */ }
  }

  function judge(middle: number, now: number) {
    if (trial && middle < trial.ms * WORTH && (middle < SLOW_MS || level === LOWEST)) return keep();
    if (middle < SLOW_MS) return;
    if (level === LOWEST) {
      giveUp();
      failed += 1;
      return;
    }
    trial ??= { from: level, ms: middle };
    level += 1;
    restUntil = now + 400;
  }

  return {
    get now() { return LEVELS[level]!; },
    ease() {
      restUntil = performance.now() + 900;
      seen = [];
      last = 0;
      // Slides cost differently, so a try that was not finished on one is not judged on the next.
      giveUp();
    },
    frame(now) {
      const ms = now - last;
      last = now;
      if (failed >= TRIES || now < restUntil || ms <= 0 || ms > 400) return;
      if (!trial && level === LOWEST) return;
      seen.push(ms);
      if (seen.length < LOOK) return;
      const middle = seen.sort((a, b) => a - b)[LOOK >> 1]!;
      seen = [];
      judge(middle, now);
    },
  };
}
