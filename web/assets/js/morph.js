// What is on screen moves into what comes next: a figure, a line, a chart drawn again with other data goes from where it
// was instead of being swapped for a new one. The movement is FinMotion's (its springs, the person's Motion choice, none
// of it under reduced motion); what is here is what FinStats' own drawings need, and the one FinMotion part it does
// differently: a figure with units ("39h 55m"), whose letters FinMotion's odometer swaps for others where they stand.

import { h } from './dom.js';
import { play, follower, gap, still } from '../finmotion/core/motion.js';
import { PARTS } from '../finmotion/parts/index.js';
import { reels } from '../finmotion/components/odometer/plan.js';

export const lerp = (a, b, p) => a + (b - a) * p;

/** Calls `paint(p)` from 0 to 1 on a spring and once more at exactly 1. With nothing to move it is called at 1 alone. */
export function morph(paint, name = 'glide') {
  if (still() || document.hidden) { paint(1); return () => {}; }
  // In hundredths: the follower rests when it is within 0.01 of its goal, which of a whole is a step one can see.
  const f = follower({ p: 0 }, ({ p }) => paint(p / 100), name);
  paint(0);
  f.to({ p: 100 });
  return () => f.stop();
}

// What each named drawing showed last, and the element it was in. Only a drawing still on the page is moved from: one left
// behind with its page is not what the reader was looking at.
const shown = new Map();
/** What the drawing called `name` shows now, for the one about to take its place; null when there is none on screen. */
export function takeOver(name) {
  const last = shown.get(name);
  if (last && last.el.isConnected) return last.state();
  shown.delete(name);
  return null;
}
/** `state()` answers what the drawing in `el` shows at that moment, halfway through a movement too. */
export const showing = (name, el, state) => shown.set(name, { el, state });

// ---------------------------------------------------------------- figures
const NUMBER = /\d+(?:[.,  ’]\d+)*/g;
/** A figure's numbers, each with the unit after it: "6d 14h" is 6 "d ", 14 "h". What stands before the first is a unit
 *  alone. `key` names the unit, so hours stay hours wherever in the figure they stand. */
export function unitsOf(text) {
  const out = [], found = [...String(text).matchAll(NUMBER)];
  if (!found.length) return [{ number: '', unit: String(text), key: 'text' }];
  if (found[0].index) out.push({ number: '', unit: text.slice(0, found[0].index), key: 'before' });
  found.forEach((m, i) => {
    const unit = text.slice(m.index + m[0].length, found[i + 1] ? found[i + 1].index : undefined);
    out.push({ number: m[0], unit, key: found.length === 1 ? 'one' : unit.trim() || String(i) });
  });
  return out;
}

const REEL = Array.from({ length: 30 }, (_, k) => String(k % 10));
const at = (v) => `translateY(calc(${-(v + 10)} * var(--fm-odometer-line)))`;
const pieces = (units) => units.flatMap((u) => [u.number && { id: u.key + '#n', number: true, text: u.number }, u.unit && { id: u.key + '#u', text: u.unit }].filter(Boolean));
const digits = (text) => [...text].map((c) => h('span', { class: /\d/.test(c) ? 'fm-odometer__col' : 'fm-odometer__char' }, c));
const box = (el) => ({ left: el.offsetLeft, width: el.offsetWidth });

/** Draws the figure `now` in `value`, moving from `before`: each number rolls from what that unit said, a unit that stays
 *  slides to its new place, one that is gone or new fades. The figure takes its new width at once and only transforms
 *  move, so nothing beside it shifts meanwhile. */
function drawFigure(value, before, now) {
  const draw = (text) => {
    const list = pieces(unitsOf(text)).map((p) => ({ ...p, el: h('span', { class: 'figure__piece' }, p.number ? digits(p.text) : p.text) }));
    return { list, drawn: h('span', { class: 'figure__drawn', 'aria-hidden': 'true' }, list.map((p) => p.el)) };
  };
  const said = h('span', { class: 'fm-odometer__said' }, now);
  const old = draw(before), next = draw(now);
  value.replaceChildren(h('span', { class: 'fm-odometer figure' }, said, old.drawn));
  const was = new Map(old.list.map((p) => [p.id, { ...p, ...box(p.el) }]));
  old.drawn.replaceWith(next.drawn);
  const ghost = (text, left, dx) => {
    const g = h('span', { class: 'figure__ghost' }, text);
    next.drawn.append(g);
    g.style.left = left + 'px';
    play(g, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: `translateX(${dx}px)` }], 'snap').finished.then(() => g.remove(), () => g.remove());
  };
  const to = new Map(next.list.map((p) => [p.id, box(p.el)]));
  for (const p of next.list) {
    const a = was.get(p.id), b = to.get(p.id);
    if (!a) play(p.el, [{ opacity: 0, transform: 'translateY(.25em)' }, { opacity: 1, transform: 'none' }], 'settle');
    else {
      // A number keeps its last digit in place, a unit its first letter.
      const dx = p.number ? a.left + a.width - b.left - b.width : a.left - b.left;
      if (Math.abs(dx) > 0.5) play(p.el, [{ transform: `translateX(${dx}px)` }, { transform: 'none' }], 'settle');
      if (p.number && a.text.length > p.text.length) ghost(a.text.slice(0, a.text.length - p.text.length), a.left, -dx);
      if (!p.number && a.text.trim() !== p.text.trim()) { ghost(a.text, a.left, -dx); play(p.el, [{ opacity: 0 }, { opacity: 1 }], 'settle'); }
    }
    if (!p.number) continue;
    const plan = reels(a ? a.text : p.text.replace(/\d/g, '0'), p.text), cols = [...p.el.children];
    plan.forEach((r, i) => {
      if (r.kind === 'char') return;
      const reel = h('span', { class: 'fm-odometer__reel' }, REEL.map((d) => h('span', null, d)));
      reel.style.transform = at(((r.to % 10) + 10) % 10);
      cols[i].replaceChildren(reel);
      // A digit the number did not have comes in where, for now, something else still stands.
      if (a && i < plan.length - a.text.length) play(cols[i], [{ opacity: 0 }, { opacity: 0, offset: 0.35 }, { opacity: 1 }], 'settle');
      if (r.from !== r.to) play(reel, [{ transform: at(r.from) }, { transform: at(r.to) }], i === plan.length - 1 ? 'snap' : 'drift', { delay: (plan.length - 1 - i) * gap('drift', value) * 1.5, fill: 'backwards' });
    });
  }
  for (const [id, a] of was) if (!to.has(id)) ghost(a.text, a.left, 0);
}

// The last figure and the last line each label showed, on this page and the ones after it.
const figures = new Map(), lines = new Map();
const labelOf = (tile) => { const l = tile && tile.querySelector('.fui-stat-tile__label'); return l ? l.textContent : null; };

const statTile = {
  name: 'stat-tile', selector: '.fui-stat-tile',
  enhance(tile) {
    const value = tile.querySelector('.fui-stat-tile__value'), key = labelOf(tile);
    // Only a figure written as text moves: a value that is something else (a placeholder, a link) is left as it is.
    if (!value || !key || value.children.length || !/\d/.test(value.textContent)) return;
    const now = value.textContent, before = tile.classList.contains('fm-roll') ? now.replace(/\d/g, '0') : figures.get(key);   // fm-roll: up from zero
    figures.set(key, now);
    if (before != null && before !== now && !still(tile)) drawFigure(value, before, now);
  },
};

// ---------------------------------------------------------------- lines
const r2 = (n) => Math.round(n * 100) / 100;
/** The height of a line of straight pieces at `x`; past its ends it stays level. */
export function heightAt(points, x) {
  const i = points.findIndex((p) => p[0] >= x);
  if (i < 0) return points[points.length - 1][1];
  if (i === 0) return points[0][1];
  const [a, b] = [points[i - 1], points[i]];
  return b[0] === a[0] ? b[1] : lerp(a[1], b[1], (x - a[0]) / (b[0] - a[0]));
}
const spark = {
  name: 'spark', selector: '.fui-stat-tile svg.spark',
  enhance(svg) {
    const line = svg.querySelector('polyline'), dot = svg.querySelector('circle'), key = labelOf(svg.closest('.fui-stat-tile'));
    const drawn = line.getAttribute('points'), to = drawn.split(' ').map((p) => p.split(',').map(Number)), from = lines.get(key);
    lines.set(key, to);
    if (!from || JSON.stringify(from) === JSON.stringify(to)) return undefined;
    // Every corner either line has, so each is drawn whole at its end of the movement.
    const xs = [...new Set([...from, ...to].map((p) => p[0]))].sort((a, b) => a - b), end = to[to.length - 1];
    return morph((p) => {
      line.setAttribute('points', p === 1 ? drawn : xs.map((x) => `${x},${r2(lerp(heightAt(from, x), heightAt(to, x), p))}`).join(' '));
      dot.setAttribute('cy', String(r2(lerp(heightAt(from, end[0]), end[1], p))));
    });
  },
};

/** What moves in FinStats: FinMotion's parts, its figures done the way above, and the sparkline beside a figure. */
export const MOVES = [...PARTS.filter((p) => p.name !== statTile.name), statTile, spark];
