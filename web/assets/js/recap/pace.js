// The story's pace: how much is drawn, by how well this device keeps up. Every device starts with everything. One that
// falls behind draws the backdrop, which is soft light whatever its size, at fewer pixels, and the cube and the card pack
// without their very finest ones. If that does not make it quicker (a screen held at 30 frames a second to save the
// battery, say), it goes back to everything, and after a second such try it stays there.

/** What each level draws: the backdrop's share of the window's pixels and of the frames, and the most pixels a point of
 *  the cube and the pack gets. */
const LEVELS = [{ scale: 0.5, every: 1, dpr: 2 }, { scale: 0.34, every: 1, dpr: 1.5 }, { scale: 0.22, every: 2, dpr: 1.25 }];
/** Frames looked at before judging, the middle one's time that is too slow (under some 45 a second), and how much quicker
 *  it has to get for the lower level to be worth it. */
const LOOK = 36, SLOW_MS = 22, WORTH = 0.88;
const KEY = 'finstats.recap.pace';

export function createPace() {
  let level = 0, last = 0, rest = 0, seen = [], failed = 0;
  let trial = null;   // { from, ms }: the level this slide began at, and how slow it was there
  try { level = Math.max(0, Math.min(LEVELS.length - 1, Math.trunc(Number(sessionStorage.getItem(KEY))) || 0)); } catch { /* private mode */ }
  const keep = () => { trial = null; try { sessionStorage.setItem(KEY, String(level)); } catch { /* private mode */ } };
  return {
    get now() { return LEVELS[level]; },
    get level() { return level; },
    /** A slide being built, or a tab come back, says nothing of the device: look away for a moment. Slides cost
     *  differently, so a trial that was not finished on one is not judged on the next. */
    ease(ms = 900) { rest = performance.now() + ms; seen = []; last = 0; if (trial) { level = trial.from; trial = null; } },
    /** Told of every frame. */
    frame(now) {
      const dt = now - last;
      last = now;
      if (failed > 1 || now < rest || dt <= 0 || dt > 400) return;
      if (!trial && level === LEVELS.length - 1) return;
      seen.push(dt);
      if (seen.length < LOOK) return;
      const middle = seen.sort((a, b) => a - b)[LOOK >> 1];
      seen = [];
      if (trial && middle < trial.ms * WORTH && (middle < SLOW_MS || level === LEVELS.length - 1)) { keep(); return; }
      if (middle < SLOW_MS) return;
      if (level === LEVELS.length - 1) { level = trial.from; trial = null; failed += 1; return; }
      trial = trial || { from: level, ms: middle };
      level += 1;
      rest = now + 400;
    },
  };
}
