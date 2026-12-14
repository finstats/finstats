// FinUI: the bottom sheet's rules, apart from any page: when one let go goes away, and where its body starts. Pure, so a
// test reads them without a page.

/** How fast a finger was going when it let go at `now`, in px/ms, down positive: over its last tenth of a second, so one
 *  held still first lets go at no speed. `moves` are { y, t }. */
export function speed(moves, now) {
  const late = moves.filter((m) => now - m.t <= 100);
  const [a, b] = [late[0], late[late.length - 1]];
  return late.length > 1 && b.t > a.t ? (b.y - a.y) / (b.t - a.t) : 0;
}

/** A sheet `height` px high, let go `dy` px below its place at `v` px/ms: 'away' when it was flicked down or less than half
 *  of it is left, 'stay' otherwise. Thrown back up, it stays. */
export function letGo(dy, height, v) {
  if (v < -0.3) return 'stay';
  return dy > height / 2 || (dy > 24 && v > 0.5) ? 'away' : 'stay';
}

/** How far a body `view` px high is scrolled to have a row in its middle: `top` px from the start of what it holds,
 *  `height` px high. One taller than the body is shown from its top. */
export const startAt = ({ top, height }, view) => Math.max(0, top - Math.max(0, (view - height) / 2));
