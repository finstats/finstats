// The recap as a story ("Play your year"): the year played full screen, one idea at a time, over a moving backdrop
// (backdrop.js) and the year's own theme songs (sound.js). Nothing moves on by itself: a tap on the right of the screen
// (or →, a swipe, a click, the space bar) goes on, the left goes back. Each slide is a small scene: what it shows, its
// colours and mood, and the title whose theme plays under it. On a phone it fills the screen like a story; on a wide
// screen the same scenes are laid out wide, the picture beside the words, with arrows at the edges.
//
// Data: `GET /api/recap` with its `play` (recap_play.rs). Words: `pages.recap.play.*`, said in the page's voice (your
// own year, somebody's by name for an administrator, or the whole server's).

import { h as build, icon, num, pct, duration, parseDay, clockTime } from '../dom.js';
import { imgItem } from '../api.js';
import { t, tParts, lang } from '../i18n.js';
import { openLayer } from '../router.js';
import { slider } from '../../finui/components/slider/slider.js';
import { createBackdrop } from './backdrop.js';
import { createPace } from './pace.js';
import { createSound } from './sound.js';
import { saveCard, heroOf, periodOf } from './share.js';
import { createCube } from './cube.js';
import { createPack } from './pack.js';

// FinUI's builder sets a style object with Object.assign, which drops custom properties (--i, --h): the scenes lean on
// them for their staggers and sizes, so they are set here, one by one.
function h(tag, props, ...kids) {
  const style = props && props.style;
  const vars = style && typeof style === 'object' ? Object.entries(style).filter(([k]) => k.startsWith('--')) : [];
  if (!vars.length) return build(tag, props, ...kids);
  const el = build(tag, { ...props, style: Object.fromEntries(Object.entries(style).filter(([k]) => !k.startsWith('--'))) }, ...kids);
  for (const [k, val] of vars) el.style.setProperty(k, val);
  return el;
}

// ---------------------------------------------------------------- words
const K = 'pages.recap.play';
const T = (key, vars) => t(`${K}.${key}`, vars);
const P = (key, vars) => tParts(`${K}.${key}`, vars);
/** The voice's form of a text: `key.you`, `key.user` (with {name}) or `key.server` (with the server's name). */
const form = (v) => (v.you ? 'you' : v.server ? 'server' : 'user');
const V = (v, key, vars) => tParts(`${K}.${key}.${form(v)}`, { name: v.who, ...vars });
const VT = (v, key, vars) => t(`${K}.${key}.${form(v)}`, { name: v.who, ...vars });

// ---------------------------------------------------------------- formatting
const L = () => lang();
const mF = () => new Intl.DateTimeFormat(L(), { month: 'long' });
const mShortF = () => new Intl.DateTimeFormat(L(), { month: 'short' });
const dayF = () => new Intl.DateTimeFormat(L(), { day: 'numeric', month: 'long' });
const dayLongF = () => new Intl.DateTimeFormat(L(), { weekday: 'long', day: 'numeric', month: 'long' });
const MONTHS = () => Array.from({ length: 12 }, (_, i) => mF().format(new Date(2024, i, 1)));
const monthOf = (ym) => { const [y, m] = String(ym).split('-').map(Number); return new Date(y, (m || 1) - 1, 1); };
const hrs = (s) => (Number(s) || 0) / 3600;
const hoursNum = (s) => num(Math.round(hrs(s)));
const dayOf = (str) => (str ? dayF().format(parseDay(str)) : '');
const atDate = (sec) => new Date(sec * 1000);
const reduced = () => typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
const ease = (k) => 1 - Math.pow(1 - k, 3);
/** A title for the sound: its theme song is asked for by the title's id (a show's, never an episode's). */
const titleOf = (r) => (r && (r.image_item_id || r.id) ? { id: r.image_item_id || r.id, name: r.name, sub: r.sub || '' } : null);

/** Animate a number from `from` to `to` over `ms`, writing `format(value)` into `el`. */
function roll(el, from, to, ms, format = (x) => num(Math.round(x)), onStep) {
  if (reduced()) { el.textContent = format(to); if (onStep) onStep(1, to); return; }
  const t0 = performance.now();
  const step = (now) => {
    const k = Math.min(1, (now - t0) / ms), val = from + (to - from) * ease(k);
    el.textContent = format(val);
    if (onStep) onStep(k, val);
    if (k < 1 && el.isConnected) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

/** A picture (a poster, a portrait), or a quiet frame when there is none. */
function pic(id, w, cls, alt = '') {
  if (!id) return h('span', { class: cls + ' is-empty' }, icon('film', 28));
  const im = h('img', { class: cls, src: imgItem(id, w), alt, decoding: 'async', onError: (e) => { e.target.replaceWith(h('span', { class: cls + ' is-empty' }, icon('film', 28))); } });
  im.draggable = false;   // set here: the builder leaves out a property that is false
  return im;
}

const line = (...kids) => h('p', { class: 'st-line st-in' }, ...kids);
const eyebrow = (...kids) => h('p', { class: 'st-eyebrow st-in' }, ...kids);
const big = (...kids) => h('h2', { class: 'st-big st-in' }, ...kids);
const b = (...kids) => h('strong', null, ...kids);
const ac = (...kids) => h('em', { class: 'st-ac' }, ...kids);

/** The facts on a card's back, or beside it on a wide screen. */
const facts = (rows) => h('dl', { class: 'st-facts' }, rows.filter(Boolean).map(([k, val]) => h('div', null, h('dt', null, k), h('dd', null, val))));

// ---------------------------------------------------------------- scenes
// Each returns { el, enter?(api), leave?() }. `api`: { music(title), hold(), pulse(), tick(), hint(), theme(), later() }.

function introScene(d, v) {
  const mark = h('div', { class: 'st-orb st-in' }, h('img', { src: '/assets/mark-dark.svg', alt: '', class: 'st-orb-mark' }));
  const el = h('div', { class: 'st-slide st-center' },
    mark,
    big(v.you ? P('intro_title.you', { name: ac(v.firstName) }) : P(`intro_title.${form(v)}`, { name: ac(v.who) })),
    line(T(d.in_progress ? 'intro_line_so_far' : 'intro_line', { year: periodOf(d) })));
  return { el };
}

function firstScene(d, v) {
  const f = d.records.first_play;
  // The clock runs from the period's first day to the first play.
  const start = Number(d.year) ? new Date(Number(d.year), 0, 1).getTime() / 1000 : d.from;
  const stamp = (sec) => `${dayF().format(atDate(sec))} · ${clockTime(atDate(sec))}`;
  const when = h('p', { class: 'st-ticker st-in' }, stamp(start));
  const intro = h('div', { class: 'st-phase' }, eyebrow(VT(v, 'first_eyebrow')), when);
  const cover = h('div', { class: 'st-cover-wrap' }, pic(f.image_item_id, 480, 'st-cover'));
  const reveal = h('div', { class: 'st-split st-phase is-later' },
    h('div', { class: 'st-art' }, cover),
    h('div', { class: 'st-words' },
      eyebrow(T('first_when', { day: dayLongF().format(atDate(f.at)), time: clockTime(atDate(f.at)) })),
      big(d.year === 'last12' ? V(v, 'first_title_last12') : V(v, 'first_title', { year: periodOf(d) })),
      line(b(f.name || t('pages.recap.unknown_title')))));
  const el = h('div', { class: 'st-slide st-center' }, intro, reveal);
  return {
    el,
    enter(api) {
      roll(when, start, f.at, 2600, stamp);
      api.later(3000, () => {
        intro.classList.add('is-gone');
        reveal.classList.remove('is-later');
        api.music(titleOf({ image_item_id: f.image_item_id, name: f.name }));
        api.pulse();
      });
    },
  };
}

const PRAISE = 6;

function hoursScene(d, v) {
  const tot = d.totals || {};
  const total = Math.round(hrs(tot.watch_s));
  const word = h('p', { class: 'st-eyebrow st-in' }, T('praise.0'));
  const count = h('p', { class: 'st-count st-in' }, '0');
  const days = (tot.watch_s || 0) / 86400;
  const active = b(t(`${K}.days_n`, { count: tot.active_days || 0 }));
  const r = d.rank;
  const after = h('div', { class: 'st-after' },
    line(days >= 1 ? P('hours_days', { days: b(days >= 10 ? num(Math.round(days)) : new Intl.NumberFormat(L(), { maximumFractionDigits: 1 }).format(days)), active }) : P('hours_spread', { active })),
    r && r.position && r.of > 1 ? h('p', { class: 'st-chip st-in' }, icon('trophy', 14), t('pages.recap.rank', { position: r.position, count: r.of })) : null);
  const title = h('div', { class: 'st-phase' }, big(V(v, 'hours_title')), line(T('hours_kept')));
  const block = h('div', { class: 'st-phase is-later st-count-block' }, word, count, h('p', { class: 'st-unit st-in' }, T('hours_unit')), after);
  const el = h('div', { class: 'st-slide st-center' }, title, block);
  return {
    el,
    enter(api) {
      api.later(1800, () => {
        title.classList.add('is-gone');
        block.classList.remove('is-later');
        roll(count, 0, total, 3400, undefined, (k) => {
          const w = T(`praise.${Math.min(PRAISE - 1, Math.floor(k * PRAISE))}`);
          if (word.textContent !== w) { word.textContent = w; api.pulse(0.5); }
        });
      });
      api.later(5600, () => after.classList.add('is-shown'));
    },
  };
}

function monthScene(d, v) {
  // Every month of the answer (the last twelve months begin inside a thirteenth), and the biggest of them by the seconds,
  // as the page's own chapter picks it: hours are rounded only where they are written.
  const rows = d.months || [];
  const vals = rows.map((m) => Number(m.watch_s) || 0);
  const max = Math.max(1, ...vals);
  const peak = vals.indexOf(Math.max(...vals));
  // Where the names do not all fit, every other one is left out, never the biggest month's: long ones (joulu, груд.) at any
  // width, thirteen of any length on a phone.
  const names = rows.map((m) => mShortF().format(monthOf(m.month)));
  const bars = h('div', { class: ['st-months st-in', rows.length > 12 && 'is-thirteen', names.some((n) => [...n].length > 4) && 'is-long'], style: { '--n': String(rows.length || 12) } }, rows.map((m, i) => h('div', { class: 'st-month' + (i === peak ? ' is-peak' : (i - peak) % 2 ? ' is-odd' : ''), style: { '--h': String(vals[i] / max), '--i': String(i) } },
    h('span', { class: 'st-month-bar' }, i === peak ? h('span', { class: 'st-month-val' }, vals[i] < 3600 ? duration(vals[i]) : hoursNum(vals[i])) : null),
    h('span', { class: 'st-month-name' }, names[i]))));
  const day = d.records && d.records.biggest_day;
  const hours = d.hours || [];
  const peakHour = hours.some((x) => x > 0) ? hours.indexOf(Math.max(...hours)) : null;
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-art' }, bars),
    h('div', { class: 'st-words' },
      eyebrow(VT(v, 'month_eyebrow')),
      big(P('month_title', { month: ac(rows[peak] ? mF().format(monthOf(rows[peak].month)) : '') })),
      line(peakHour != null ? [P('month_hour', { hour: b(clockTime(new Date(2024, 0, 1, peakHour))) }), ' '] : null,
        day ? P('month_day', { day: b(dayLongF().format(parseDay(day.date))), time: b(duration(day.watch_s)) }) : null)));
  return { el };
}

/** "the early 80s", "the late 2010s": a decade and its part, in the page's language. */
function eraName(e) {
  const decade = e.decade >= 1900 && e.decade < 2000 ? T('decade_short', { n: String(e.decade % 100).padStart(2, '0') }) : T('decade_long', { n: String(e.decade) });
  return T(`era_name.${e.part}`, { decade });
}

function eraScene(d, v) {
  const e = d.play.era;
  const now = new Date().getFullYear();
  const yearEl = h('p', { class: 'st-count st-in' }, String(now));
  const oldest = e.oldest;
  const moved = e.from && e.to && eraName(e.from) !== eraName(e.to);
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-art' }, h('div', { class: 'st-vinyl st-in' }, h('div', { class: 'st-vinyl-disc' }, pic(oldest && oldest.image_item_id, 300, 'st-vinyl-label')), yearEl)),
    h('div', { class: 'st-words' },
      eyebrow(VT(v, 'era_eyebrow')),
      big(P('era_title', { era: ac(eraName(e)) })),
      line(moved ? [P('era_moved', { from: b(eraName(e.from)), to: b(eraName(e.to)) }), ' '] : null,
        oldest ? P('era_oldest', { title: b(oldest.name || ''), year: String(oldest.year) }) : null)));
  return {
    el,
    enter(api) { roll(yearEl, now, e.year, 2600, (x) => String(Math.round(x))); api.later(2600, () => api.pulse()); },
  };
}

function genresScene(d, v) {
  const rows = d.play.genres.filter((g) => g.top_title);
  let active = 0, apiRef = null;
  const list = h('ol', { class: 'st-list st-in' }, rows.map((g, i) => h('li', null, h('button', {
    type: 'button', class: 'st-row' + (i === 0 ? ' is-active' : ''), 'data-tap': '1',
    onClick: (e) => { e.stopPropagation(); choose(i, true); },
  }, h('span', { class: 'st-row-n' }, String(i + 1)), h('span', { class: 'st-row-main' }, h('span', { class: 'st-row-name' }, g.name), h('span', { class: 'st-row-sub' }, T('genres_row', { title: g.top_title.name || '' }))), h('span', { class: 'st-eq', 'aria-hidden': 'true' }, h('i'), h('i'), h('i'))))));
  function choose(i, byHand) {
    active = i;
    [...list.querySelectorAll('.st-row')].forEach((r, j) => r.classList.toggle('is-active', j === i));
    if (apiRef) { apiRef.music(titleOf(rows[i].top_title)); if (byHand) apiRef.hold(); }
  }
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-words' }, eyebrow(T('genres_count', { count: d.play.genres_count || rows.length })), big(V(v, 'genres_big')), line(T('genres_tap'))),
    h('div', { class: 'st-art' }, list));
  return { el, enter(api) { apiRef = api; choose(active, false); } };
}

// The cube's six faces, in face order, and the persona each one is. A creature of habit wears its clock on every face.
const PERSONAS = [['night_owl', 'moon'], ['early_bird', 'sun'], ['binge_watcher', 'tv'], ['movie_buff', 'film'], ['weekend_warrior', 'calendar'], ['music_lover', 'music']];

function personaScene(d, v) {
  const p = d.persona;
  const at = Math.max(0, PERSONAS.findIndex(([k]) => k === p.key));
  const names = PERSONAS.map(([, ico]) => (PERSONAS.some(([k]) => k === p.key) ? ico : 'clock'));
  // The cube is drawn in WebGL (cube.js), with true rounded edges; the CSS one stands in where there is no WebGL.
  const canvas = h('canvas', { class: 'st-cube-canvas', 'aria-hidden': 'true' });
  const stage = h('div', { class: 'st-cube-stage st-in' }, canvas);
  let gl = null, cssCube = null;
  const prev = (d.versus && d.versus.watch_s) || 0, now = (d.totals && d.totals.watch_s) || 0;
  const change = prev > 0 ? (now - prev) / prev : null;
  // Inside a sentence it is a common noun: small in every language here but German.
  const said = t(`pages.recap.persona.name.${p.key}`), name = L().startsWith('de') ? said : said.toLocaleLowerCase(L());
  const reveal = h('div', { class: 'st-words st-phase is-later' },
    eyebrow(VT(v, 'persona_eyebrow')),
    big(V(v, 'persona_big', { persona: ac(name) })),
    line(p.line || '', p.line ? t('pages.recap.full_stop') : '',
      change != null && Math.abs(change) >= 0.05 ? [' ', P(change > 0 ? 'persona_more' : 'persona_less', { share: b(`${Math.round(Math.abs(change) * 100)}%`) })] : null));
  const intro = h('div', { class: 'st-words st-phase' }, big(VT(v, 'persona_intro')), line(T('persona_ask')));
  const el = h('div', { class: 'st-slide st-split' }, h('div', { class: 'st-art' }, stage), intro, reveal);
  return {
    el,
    enter(api) {
      gl = createCube(canvas, names, { reducedMotion: reduced(), pace: api.pace });
      if (gl) gl.spin(at, 3200);
      else {
        const faces = ['front', 'right', 'back', 'left', 'top', 'bottom'];
        cssCube = h('div', { class: 'st-cube' }, names.map((ico, i) => h('div', { class: `st-face st-face-${faces[i]}` }, icon(ico, 64))));
        canvas.replaceWith(cssCube);
        const end = [[0, 0], [0, -90], [0, -180], [0, 90], [-90, 0], [90, 0]][at];
        const fin = `rotateX(${-14 + 720 + end[0]}deg) rotateY(${24 + 1080 + end[1]}deg)`;
        if (reduced()) cssCube.style.transform = fin;
        else cssCube.animate([{ transform: 'rotateX(-20deg) rotateY(30deg)' }, { transform: fin }], { duration: 3200, easing: 'cubic-bezier(.15,.7,.2,1)', fill: 'forwards' });
      }
      api.later(3000, () => { intro.classList.add('is-gone'); reveal.classList.remove('is-later'); api.pulse(); });
    },
    leave() { if (gl) gl.destroy(); },
  };
}

function interludeScene(lines) {
  return () => ({ el: h('div', { class: 'st-slide st-center' }, ...lines()) });
}

/** The wall's size, and the places on it a poster can be lit in: inside its outer ring, and on this screen. A narrow one
 *  shows the three middle columns, a phone on its side only the upper rows. The show's own poster hangs in any of them, a
 *  different place each time, by one rule for every rank: a place kept for the year's #1 (it was the middle once) tells
 *  it before the light does. */
const WALL_COLS = 7, WALL_ROWS = 5;
function wallPlaces() {
  const side = innerWidth < 700 ? 2 : 1, below = innerHeight < 500 ? 2 : 1;
  return Array.from({ length: WALL_COLS * WALL_ROWS }, (_, i) => i).filter((i) => {
    const row = Math.floor(i / WALL_COLS), col = i % WALL_COLS;
    return row >= 1 && row < WALL_ROWS - below && col >= side && col < WALL_COLS - side;
  });
}

/** How much further back than on a wide screen the wall hangs (--far), so that every poster which can be lit is whole on
 *  this one, through the camera's drift and its own lift; measured: what is lit spans 490 px over three columns, 810 over
 *  five. The tilt sinks a wall further back, so an upright screen has it higher by as much (--lift). */
function wallAt() {
  const low = innerHeight < 500, far = Math.max(low ? 1.1 : 1, (innerWidth < 700 ? 575 : 900) / innerWidth);
  return { '--far': far.toFixed(3), '--lift': low ? '0%' : `${(22 * (far - 1)).toFixed(1)}%` };
}

/** A poster, a box or a card kept dark until it is told (the year's #1s): a dark face with a question mark and a
 *  breathing rim of the slide's light, which fades away when `tell` adds `is-revealed`. */
const veil = () => h('span', { class: 'st-veil', 'aria-hidden': 'true' }, '?');
/** The flash of light a #1 is told with. */
const burstEl = () => h('span', { class: 'st-burst', 'aria-hidden': 'true' });
function flash(el) { el.classList.remove('go'); void el.offsetWidth; el.classList.add('go'); }

/** The wall of posters the countdown flies through. After it flies in it waits: a glance of light hops from poster to
 *  poster (for the year's show it also settles, now and then, on one as if it were the one: a fake pick, never a top 3
 *  show's poster); at last the show's own poster lights up and the camera dives into it. The wall turns flat, the other
 *  posters fall away, and the poster comes forward until it is exactly where and as large as the poster the slide
 *  shows, so the one becomes the other without a cut. The year's show keeps the wall waiting three times as long. */
export function countdownScene(d, v, rank, s) {
  const places = wallPlaces();
  const WALL_PICK = places[Math.floor(Math.random() * places.length)];
  // No poster of the top three on the wall but this show's own: the #3 wall must not give away #1.
  const top3 = new Set((d.play.shows || []).slice(0, 3).map((x) => x.image_item_id).filter(Boolean));
  const others = (d.play.wall || []).filter((p) => p && !top3.has(p));
  const wall = others.length ? others : [s.image_item_id];
  const tiles = Array.from({ length: WALL_COLS * WALL_ROWS }, (_, i) => (i === WALL_PICK ? s.image_item_id : wall[(i * 7 + rank * 3) % wall.length]));
  const plane = h('div', { class: 'st-wall-plane', style: wallAt() }, tiles.map((p, i) => {
    const dist = Math.hypot(Math.floor(i / WALL_COLS) - Math.floor(WALL_PICK / WALL_COLS), (i % WALL_COLS) - (WALL_PICK % WALL_COLS));
    return h('div', { class: 'st-tile' + (i === WALL_PICK ? ' is-pick' : ''), style: { '--dist': dist.toFixed(2) } }, pic(p, i === WALL_PICK ? 480 : 160, 'st-tile-img'));
  }));
  const wallEl = h('div', { class: 'st-wall' }, plane);
  const eps = t('terms.episode', { count: s.episodes || 0 });
  const fact = rank === 1
    ? (s.first_day ? P('cd_first', { day: b(dayOf(s.first_day)), episodes: b(eps) }) : [b(eps), t('pages.recap.full_stop')])
    : rank === 2 && s.weeks_in_a_row >= 2 ? P('cd_weeks', { weeks: b(T('weeks_n', { count: s.weeks_in_a_row })) })
      : s.best_month ? P('cd_month', { episodes: b(eps), month: b(MONTHS()[s.best_month - 1]) }) : [b(eps), t('pages.recap.full_stop')];
  const cover = pic(s.image_item_id, 480, 'st-cover');
  cover.style.animation = 'none';
  const burst = burstEl();
  const words = h('div', { class: 'st-words st-hold' },
    h('p', { class: 'st-rank st-in' }, `#${rank}`),
    h('div', { class: 'st-group' },
      big(h('a', { href: `/items/${s.id}`, class: 'st-name', 'data-tap': '1' }, s.name || t('pages.recap.unknown_show'))),
      s.sub ? line(s.sub) : null,
      line(...[fact].flat()),
      rank === 1 ? h('p', { class: 'st-chip st-in' }, icon('crown', 14), VT(v, 'show_of_year')) : null));
  const reveal = h('div', { class: 'st-split st-phase is-later is-still st-masked' },
    h('div', { class: 'st-art' }, burst, h('div', { class: 'st-cover-wrap' }, cover)), words);
  const el = h('div', { class: 'st-slide st-center' }, wallEl, reveal);
  let anim = null;

  function land(api) {
    reveal.classList.add('is-shown');
    api.later(450, () => wallEl.classList.add('is-landed'));
    requestAnimationFrame(() => words.classList.add('is-shown'));
    if (rank === 1) flash(burst);
    api.pulse(rank === 1 ? 1 : 0.8);
  }
  function dive(api) {
    reveal.classList.remove('is-later');
    const to = cover.getBoundingClientRect(), wr = wallEl.getBoundingClientRect();
    const pick = plane.children[WALL_PICK];
    const w0 = pick.offsetWidth;
    api.music(titleOf(s));   // the theme comes in as the camera dives
    if (reduced() || !w0 || !to.width) { land(api); return; }
    // The poster's size and place, said in the wall's own space: at depth z under a 700 px perspective a thing looks
    // P / (P - z) times its size; and the dive moves the wall so that the poster's own spot on it, not the wall's
    // middle, lands on the poster.
    const PERSP = 700, sc = to.width / w0, z = PERSP - PERSP / sc;
    const pw = pick.offsetWidth, ph = pick.offsetHeight;
    const ox = pick.offsetLeft + pw / 2 - plane.offsetWidth / 2, oy = pick.offsetTop + ph / 2 - plane.offsetHeight / 2;
    const tx = (to.left + to.width / 2 - (wr.left + wr.width / 2)) / sc - ox;
    const ty = (to.top + to.height / 2 - (wr.top + wr.height / 2)) / sc - oy;
    const from = getComputedStyle(plane).transform;
    plane.style.animation = 'none';
    wallEl.classList.add('is-diving');
    api.pulse(0.6);
    anim = plane.animate([
      { transform: from },
      { transform: `translate(-50%, -50%) translate3d(${tx}px, ${ty}px, ${z}px)` },
    ], { duration: 1500, easing: 'cubic-bezier(.7,0,.2,1)', fill: 'forwards' });
    anim.finished.then(() => land(api), () => {});
  }
  return {
    el,
    enter(api) {
      const pick = plane.children[WALL_PICK];
      if (reduced()) { pick.classList.add('is-lit'); api.later(0, () => dive(api)); return; }
      // The wait, in steps: hop (a glance from poster to poster, quicker and quicker) and fake (it settles on a poster
      // and lights it as if it were the one). #3 and #2 only hop, for five seconds; the year's show waits fifteen, and fakes.
      const plan = rank === 1
        ? [['hop', 2600], ['fake', 3000], ['hop', 3200], ['fake', 3000], ['hop', 3200]]
        : [['hop', 5000]];
      const IN = 2400;
      // A fake is never this show, nor a poster of the top three (none hang here but this one), nor one where it would not be seen.
      const tempting = [...plane.children].filter((x, i) => i !== WALL_PICK && places.includes(i));
      let prev = null;
      const unglance = () => { if (prev) prev.classList.remove('is-glance', 'is-tempt'); prev = null; };
      const hop = (left, total) => {
        if (left <= 0) return;
        const pool = [...plane.children].filter((x, i) => i !== WALL_PICK && x !== prev);
        unglance();
        prev = pool[Math.floor(Math.random() * pool.length)];
        prev.classList.add('is-glance');
        api.tick();
        const gap = Math.max(110, 560 - 430 * (1 - left / total));
        api.later(Math.min(gap, left), () => hop(left - gap, total));
      };
      let at = IN + 300;
      for (const [kind, ms] of plan) {
        if (kind === 'hop') api.later(at, () => hop(ms, ms));
        else api.later(at, () => {
          unglance();
          prev = tempting[Math.floor(Math.random() * tempting.length)];
          if (prev) { prev.classList.add('is-tempt'); api.pulse(0.45); api.tick(2.2); }
        });
        at += ms;
      }
      api.later(at, () => { unglance(); pick.classList.add('is-lit'); api.pulse(0.8); api.tick(2.6); });
      api.later(at + 1200, () => dive(api));
    },
    leave() { if (anim) anim.cancel(); },
  };
}

/** Bars of the twelve months, inside an opened row. `unit` writes a value with what it counts (an actor's are minutes). */
function monthBars(values, unit) {
  const max = Math.max(1, ...values);
  const peak = values.indexOf(Math.max(...values));
  const months = MONTHS();
  return h('div', { class: 'st-minibars' }, h('div', { class: 'st-minibars-in' }, values.map((x, i) => h('span', { class: 'st-minibar' + (i === peak ? ' is-peak' : ''), title: `${months[i]}: ${unit(x)}`, style: { '--h': String(x / max) } })),
    h('span', { class: 'st-minibars-peak' }, peak >= 0 && values[peak] > 0 ? `${T('most_in', { month: months[peak] })} · ${unit(values[peak])}` : '')));
}

/** A ranked list of five, with all of it (and the months of each) behind "See all". */
function topListScene(d, v, { title, rows, kind, value, unit, round }) {
  let apiRef = null;
  const row = (r, i, full) => {
    const open = h('div', { class: 'st-row-open' }, monthBars(r.months || [], unit));
    const btn = h('button', { type: 'button', class: 'st-row', 'data-tap': '1', onClick: (e) => {
      e.stopPropagation();
      btn.parentElement.classList.toggle('is-open');
      if (apiRef) { apiRef.hold(); const s = kind === 'person' ? titleOf(r.top_title) : titleOf(r); if (s) apiRef.music(s); }
    } },
    h('span', { class: 'st-row-n' }, String(i + 1)),
    pic(kind === 'person' ? (r.has_image ? r.id : null) : r.image_item_id, 120, 'st-row-img' + (round ? ' is-round' : '')),
    h('span', { class: 'st-row-main' }, h('span', { class: 'st-row-name' }, r.name || t('pages.recap.unknown_title')), r.sub ? h('span', { class: 'st-row-sub' }, r.sub) : null),
    h('span', { class: 'st-row-val' }, value(r)), icon('chevronDown', 16, 'st-row-more'));
    return h('li', { class: full ? null : 'st-in', style: { '--i': String(i) } }, btn, open);
  };
  const sheet = h('div', { class: 'st-sheet', role: 'dialog', 'aria-label': title, 'data-tap': '1' },
    h('div', { class: 'st-sheet-head' }, h('h3', null, title), h('button', { type: 'button', class: 'st-icon-btn', 'aria-label': T('close_list'), onClick: (e) => { e.stopPropagation(); sheet.classList.remove('is-open'); } }, icon('x', 18))),
    h('ol', { class: 'st-list st-list-full' }, rows.map((r, i) => row(r, i, true))));
  const el = h('div', { class: 'st-slide st-split st-listy' },
    h('div', { class: 'st-words' }, eyebrow(T('top_n', { count: rows.length })), big(title),
      rows.length > 5 ? h('button', { type: 'button', class: 'st-pill st-in', 'data-tap': '1', onClick: (e) => { e.stopPropagation(); sheet.classList.add('is-open'); if (apiRef) apiRef.hold(); } }, icon('listOrdered', 15), T('see_all', { count: rows.length })) : null),
    h('div', { class: 'st-art' }, h('ol', { class: 'st-list' }, rows.slice(0, 5).map((r, i) => row(r, i, false)))),
    sheet);
  return { el, enter(api) { apiRef = api; } };
}

/** The year's films as a stack of cases to flip through, the film of the year last, at the front, dark until told. */
function crateScene(d, v) {
  const films = d.play.movies.slice(0, 8).reverse();   // the year's film last, at the front
  let at = 0, apiRef = null;
  const lastVeil = veil();
  const burst = burstEl();
  let told = false;
  const sleeves = films.map((a, i) => h('div', { class: 'st-sleeve', style: { '--i': String(i), '--n': String(films.length) } }, pic(a.image_item_id, 480, 'st-sleeve-img'), i === films.length - 1 ? lastVeil : null));
  const crate = h('div', { class: 'st-crate st-in', 'data-tap': '1', role: 'group', tabindex: '0', 'aria-label': T('crate_aria') }, sleeves, h('div', { class: 'st-crate-box' }));
  const name = h('p', { class: 'st-line st-in' }, '');
  const title = h('h2', { class: 'st-big st-in' }, T('crate_title'));
  const sub = h('p', { class: 'st-line st-in' }, T('crate_hint'));
  function show(i, byHand) {
    at = Math.max(0, Math.min(films.length - 1, i));
    sleeves.forEach((s, j) => {
      s.classList.toggle('is-flipped', j < at);
      s.classList.toggle('is-front', j === at);
      s.style.setProperty('--k', String(Math.max(0, j - at)));
      s.style.zIndex = String(films.length - Math.abs(j - at));
    });
    const a = films[at], last = at === films.length - 1;
    if (last && !told) {
      // The year's film, dark at the front of the stack, then told after a beat.
      title.textContent = T('crate_last');
      name.replaceChildren();
      sub.replaceChildren();
      if (apiRef) {
        apiRef.music(null);
        apiRef.later(1800, () => {
          told = true;
          lastVeil.classList.add('is-revealed');
          flash(burst);
          if (at === films.length - 1) show(at, false);
          apiRef.pulse(1);
        });
      }
      return;
    }
    title.textContent = last ? (a.name || t('pages.recap.unknown_title')) : T('crate_title');
    name.replaceChildren(...[last
      ? P('crate_last_line', { year: b(a.sub || ''), times: b(T('times_n', { count: a.plays || 0 })), time: duration(a.watch_s) })
      : [b(`#${films.length - at}`), '  ', a.name || '', a.sub ? ` · ${a.sub}` : '']].flat(3).filter((x) => x !== null && x !== ''));
    sub.replaceChildren(last ? h('span', { class: 'st-chip' }, icon('film', 14), VT(v, 'film_of_year')) : T('crate_hint'));
    if (apiRef) { apiRef.music(titleOf(a)); if (byHand) apiRef.hold(); if (last) apiRef.pulse(); }
  }
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-art' }, burst, crate),
    h('div', { class: 'st-words' }, eyebrow(VT(v, 'crate_eyebrow')), title, name, sub));
  // Slide to flip: the front case follows the finger (or the mouse), leaning with it; let go past a little way and it
  // flips, right to the next film, left back to the one before; short of that it springs back. A tap flips on.
  let sx = null, dragX = 0;
  const front = () => sleeves[at];
  const follow = (dx) => {
    const f = front();
    if (!f) return;
    f.style.transition = 'none';
    f.style.transform = `translateX(${dx * 0.7}px) rotateY(${dx * 0.09}deg) rotateZ(${dx * 0.025}deg)`;
  };
  const settle = () => { const f = front(); if (f) { f.style.transition = ''; f.style.transform = ''; } };
  crate.addEventListener('pointerdown', (e) => {
    e.stopPropagation();
    sx = e.clientX;
    dragX = 0;
    crate.setPointerCapture(e.pointerId);
  });
  crate.addEventListener('pointermove', (e) => {
    if (sx == null) return;
    dragX = e.clientX - sx;
    if (Math.abs(dragX) > 4) follow(dragX);
  });
  const release = (e) => {
    e.stopPropagation();
    if (sx == null) return;
    sx = null;
    const dx = dragX;
    settle();
    if (Math.abs(dx) < 6) show(at + 1, true);                 // a tap
    else if (dx >= 50) show(at + 1, true);                    // slid right: the next one
    else if (dx <= -50) show(at - 1, true);                   // slid left: back
    else if (apiRef) apiRef.tick(0.6);                        // not far enough: it springs back
  };
  crate.addEventListener('pointerup', release);
  crate.addEventListener('pointercancel', (e) => { sx = null; settle(); e.stopPropagation(); });
  crate.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.stopPropagation(); show(at + 1, true); } });
  crate.addEventListener('click', (e) => e.stopPropagation());
  return { el, enter(api) { apiRef = api; show(0, false); } };
}

/** A card face down, as a page element: the card back every card in the story shows before it is turned. */
const cardCover = () => h('div', { class: 'st-card-face st-card-cover' },
  h('span', { class: 'st-card-cover-ring' }, h('img', { src: '/assets/mark-dark.svg', alt: '', class: 'st-card-cover-mark' })));

/**
 * The pack: the 3D pouch (pack.js) with five cards inside that are page elements of the same size as the actor cards.
 * The front one is not a likeness of the first actor card but that card itself: `dealt` (the next slide, built here,
 * face down) lends its card to the fan, and going on moves that very card back into its place on that slide, where it
 * turns over. Nothing is swapped, so nothing can be seen changing.
 */
function packScene(d, v, dealt) {
  // The first actor card, borrowed from its slide; a slot of the same size keeps its place there.
  const hero = dealt.el.querySelector('.st-card-holder');
  const slot = h('div', { class: 'st-card-slot' });
  hero.replaceWith(slot);
  hero.classList.add('st-fan-card', 'is-hero');
  hero.style.setProperty('--k', '0');
  hero.style.setProperty('--i', '0');
  const others = [-2, -1, 1, 2].map((k, i) => h('div', { class: 'st-card-holder st-fan-card', style: { '--k': String(k), '--i': String(i + 1) } }, h('div', { class: 'st-card is-covered' }, cardCover())));
  const fan = h('div', { class: 'st-fan', 'aria-hidden': 'true' }, ...others, hero);
  const canvas = h('canvas', { class: 'st-pack-canvas', 'aria-hidden': 'true' });
  const sparks = h('span', { class: 'st-pack-sparks', 'aria-hidden': 'true' }, Array.from({ length: 16 }, (_, i) => h('i', { style: { '--a': `${-160 + i * 9 + (i % 3) * 4}deg`, '--r': String(0.6 + (i * 37 % 10) / 14), '--i': String(i) } })));
  const holder = h('div', { class: 'st-pack3d st-in', 'data-tap': '1', role: 'button', tabindex: '0', 'aria-label': T('pack_aria') }, fan, canvas, sparks);
  const say = h('p', { class: 'st-line st-in' }, T('pack_say'));
  const count = d.play.people_count || d.play.people.length;
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-art' }, holder),
    h('div', { class: 'st-words' }, eyebrow(T('pack_eyebrow')),
      big(V(v, 'pack_big', { actors: ac(T('actors_n', { count })) })),
      say));
  let pack = null, fanned = false, apiRef = null;
  return {
    el,
    enter(api) {
      apiRef = api;
      const opened = () => {
        api.pulse(1);
        api.tick(2.6);
        holder.classList.add('is-sparking');
        say.textContent = T('pack_open');
        // The cards rise out of the open top while the pouch drops away beneath them, then gather and fan out.
        api.later(reduced() ? 0 : 250, () => fan.classList.add('is-rising'));
        api.later(reduced() ? 0 : 1500, () => { fan.classList.add('is-fanned'); });
        api.later(reduced() ? 0 : 2500, () => { fanned = true; api.hint(); });
      };
      pack = createPack(canvas, { print: { band: T('pack_band'), title: T('pack_print_title', { year: periodOf(d) }), foot: T('pack_print_foot') }, reducedMotion: reduced(), pace: api.pace, onOpen: opened });
      if (!pack) {
        // No WebGL: the cards are simply shown on a tap.
        canvas.remove();
        holder.classList.add('is-flat');
        holder.addEventListener('click', (e) => { e.stopPropagation(); if (!fan.classList.contains('is-rising')) opened(); });
        return;
      }
      // Slide to tear: the strip follows the finger along the top; a tap tears it in one go.
      let from = null, moved = 0, lastTick = 0;
      holder.addEventListener('pointerdown', (e) => {
        e.stopPropagation();
        if (pack.opened) return;
        from = e.clientX;
        moved = 0;
        holder.setPointerCapture(e.pointerId);
      });
      holder.addEventListener('pointermove', (e) => {
        const r = holder.getBoundingClientRect();
        pack.lean((e.clientX - r.left) / r.width - 0.5, (e.clientY - r.top) / r.height - 0.5);
        if (from == null || pack.opened) return;
        moved = Math.max(moved, Math.abs(e.clientX - from));
        const k = Math.max(0, e.clientX - from) / (r.width * 0.55);
        pack.tearTo(k);
        // The foil crackles as it goes: a soft tick every little way.
        if (Math.abs(k - lastTick) > 0.12) { lastTick = k; api.tick(0.8); }
      });
      const up = (e) => {
        e.stopPropagation();
        if (from == null) return;
        from = null;
        lastTick = 0;
        if (pack.opened) return;
        if (moved < 8) {
          // A tap: it unzips by itself, the hot spot running the seal with a run of soft ticks.
          pack.unzip(1300);
          [0, 150, 300, 430, 550, 660, 760, 850, 930, 1000, 1070, 1140, 1200].forEach((ms, i) => api.later(ms, () => api.tick(0.7 + i * 0.05)));
        } else pack.release();
      };
      holder.addEventListener('pointerup', up);
      holder.addEventListener('pointercancel', up);
      holder.addEventListener('click', (e) => e.stopPropagation());
      holder.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.stopPropagation(); pack.unzip(1300); } });
    },
    /**
     * With the cards fanned, deal: lay the next slide out unseen in `container`, move the front card (its own card) to
     * where its slot is there while the others fall away, put it into the slot, and resolve with that slide's scene.
     */
    deal(container) {
      if (!fanned) return null;
      dealt.el.classList.add('is-staged', 'is-in');
      container.append(dealt.el);
      const to = slot.getBoundingClientRect();
      // Where the card sits without the fan's turn, to measure the move from.
      const was = hero.style.transform;
      hero.style.transition = 'none';
      const fromT = getComputedStyle(hero).transform;
      hero.style.transform = 'none';
      const base = hero.getBoundingClientRect();
      hero.style.transform = was;
      const dx = to.left + to.width / 2 - (base.left + base.width / 2), dy = to.top + to.height / 2 - (base.top + base.height / 2);
      fan.classList.add('is-dealing');
      if (apiRef) apiRef.tick(1.2);
      const move = hero.animate([{ transform: fromT }, { transform: `translate(${dx}px, ${dy}px)` }],
        { duration: reduced() ? 1 : 750, easing: 'cubic-bezier(.65,0,.25,1)', fill: 'forwards' });
      return move.finished.then(() => {
        dealt.el.classList.remove('is-in');
        hero.classList.remove('st-fan-card', 'is-hero');
        hero.style.removeProperty('--k');
        hero.style.removeProperty('--i');
        hero.style.transform = '';
        slot.replaceWith(hero);
        move.cancel();
        hero.style.transition = '';
        return dealt;
      });
    },
    leave() { if (pack) pack.destroy(); },
  };
}

function actorCardScene(d, v, rank, a) {
  const place = a.place;
  const strip = T('card_strip', { year: periodOf(d), rank: String(rank) });
  const front = h('div', { class: 'st-card-face st-card-front' },
    h('span', { class: ['st-card-strip', strip.length > 18 && 'is-long'] }, strip),
    pic(a.has_image ? a.id : null, 480, 'st-card-photo'),
    h('span', { class: 'st-card-name' }, a.name),
    h('span', { class: 'st-card-stats' },
      h('span', null, h('i', null, T('card_hours')), hoursNum(a.watch_s)),
      h('span', null, h('i', null, place ? T('card_here') : T('card_titles')), place ? `#${place.position} / ${place.of}` : num(a.titles))),
    h('span', { class: 'st-card-glare' }),
    rank === 1 ? veil() : null);
  const backFacts = [
    a.first_day ? [T('card_first'), dayOf(a.first_day)] : null,
    a.titles != null ? [T('card_titles_long'), num(a.titles)] : null,
    a.days != null ? [T('card_days'), num(a.days)] : null,
    a.weeks_in_a_row ? [T('card_weeks'), num(a.weeks_in_a_row)] : null,
  ];
  const top = a.top_title;
  const back = h('div', { class: 'st-card-face st-card-back' },
    h('span', { class: 'st-card-strip' }, strip),
    h('span', { class: 'st-card-name' }, a.name),
    facts(backFacts),
    top ? h('span', { class: 'st-card-top' }, pic(top.image_item_id, 120, 'st-card-top-img'), h('span', null, h('i', null, T('card_top')), top.name)) : null,
    h('span', { class: 'st-card-glare' }));
  // Dealt face down from the pack, the same back as the cards fanned there, then turned over.
  const cover = cardCover();
  const card = h('div', { class: 'st-card is-covered' }, front, back, cover);
  const holder = h('button', { type: 'button', class: 'st-card-holder st-in', 'data-tap': '1', 'aria-label': T('card_aria', { name: a.name }) }, card);
  const sparks = rank === 1 ? h('div', { class: 'st-sparks', 'aria-hidden': 'true' }, Array.from({ length: 18 }, (_, i) => h('i', { style: { '--i': String(i), '--x': String((i * 37) % 100), '--y': String((i * 61) % 100) } }))) : null;
  const time = b(duration(a.watch_s));
  const said = place && place.position === 1 ? P('card_line_top', { time }) : place ? P('card_line_place', { time, position: String(place.position), count: place.of }) : P('card_line', { time });
  const el = h('div', { class: 'st-slide st-split' + (rank === 1 ? ' st-gold' : '') },
    sparks,
    h('div', { class: 'st-art' }, holder, h('p', { class: 'st-hint-line st-in' }, T('card_hint'))),
    h('div', { class: 'st-words' },
      h('p', { class: 'st-rank st-in' }, rank === 1 ? VT(v, 'actor_of_year') : `#${rank}`),
      rank === 1 ? h('p', { class: 'st-line st-tease' }, T('card_tease')) : null,
      h('div', { class: 'st-group' + (rank === 1 ? ' st-hush' : '') },
        big(h('a', { href: `/people/${a.id}`, class: 'st-name', 'data-tap': '1' }, a.name)),
        line(said),
        h('div', { class: 'st-wide-only st-in' }, facts(backFacts)))));
  const cardBurst = burstEl();
  el.querySelector('.st-art').prepend(cardBurst);
  let apiRef = null;
  let turning = false;
  // A turn in one animation: from `from` to edge-on, through it, and back to `to`; the faces change on the frame the card
  // is edge-on. (Two animations left a frame between them where the card lay flat with the new face already showing.)
  const turnOver = (from, edgeIn, edgeOut, to, msIn, msOut, swap) => {
    const total = msIn + msOut, at = msIn / total;
    card.style.transition = 'none';
    const anim = card.animate([
      { transform: from, offset: 0, easing: 'ease-in' },
      { transform: edgeIn, offset: at },
      { transform: edgeOut, offset: Math.min(1, at + 0.0001), easing: 'cubic-bezier(.2,.9,.3,1.2)' },
      { transform: to, offset: 1 },
    ], { duration: total });
    let swapped = false;
    const watch = () => {
      if (swapped) return;
      if ((anim.currentTime || 0) >= msIn || anim.playState === 'finished') { swapped = true; swap(); return; }
      requestAnimationFrame(watch);
    };
    requestAnimationFrame(watch);
    return anim.finished.then(() => { if (!swapped) { swapped = true; swap(); } card.style.transition = ''; }, () => { card.style.transition = ''; });
  };
  holder.addEventListener('click', async (e) => {
    e.stopPropagation();
    if (apiRef) apiRef.hold();
    if (turning) return;
    turning = true;
    const tilt = getComputedStyle(card).transform;
    const base = tilt && tilt !== 'none' ? tilt : '';
    if (reduced()) card.classList.toggle('is-flipped');
    else await turnOver(`${base} rotateY(0deg)`, `${base} rotateY(90deg)`, `${base} rotateY(-90deg)`, `${base} rotateY(0deg)`, 200, 260, () => card.classList.toggle('is-flipped'));
    turning = false;
  });
  holder.addEventListener('pointermove', (e) => {
    const r = holder.getBoundingClientRect();
    const x = (e.clientX - r.left) / r.width - 0.5, y = (e.clientY - r.top) / r.height - 0.5;
    holder.style.setProperty('--rx', `${(-y * 14).toFixed(2)}deg`);
    holder.style.setProperty('--ry', `${(x * 18).toFixed(2)}deg`);
    holder.style.setProperty('--gx', `${((x + 0.5) * 100).toFixed(1)}%`);
    holder.style.setProperty('--gy', `${((y + 0.5) * 100).toFixed(1)}%`);
  });
  holder.addEventListener('pointerleave', () => { holder.style.setProperty('--rx', '0deg'); holder.style.setProperty('--ry', '0deg'); });
  return {
    el,
    enter(api) {
      apiRef = api;
      // The deal: the card arrives face down (from the pack's hand, already in place and full size; else at the fan's
      // size), then turns over.
      if (reduced()) card.classList.remove('is-covered');
      else {
        turning = true;
        const handed = api.seamless;
        card.style.transition = 'none';
        card.style.transform = handed ? '' : 'translateY(4%) scale(.64) rotateZ(-2deg)';
        api.later(handed ? 140 : 420, async () => {
          const turned = handed
            ? turnOver('scale(1) rotateY(0deg)', 'scale(.96) translateZ(40px) rotateY(90deg)', 'scale(.96) translateZ(40px) rotateY(-90deg)', 'scale(1) rotateY(0deg)', 260, 420, () => { card.classList.remove('is-covered'); api.tick(1.6); })
            : turnOver('translateY(4%) scale(.64) rotateZ(-2deg) rotateY(0deg)', 'translateY(1%) scale(.86) rotateZ(-1deg) rotateY(90deg)', 'translateY(1%) scale(.86) rotateZ(-1deg) rotateY(-90deg)', 'scale(1) rotateY(0deg)', 300, 420, () => { card.classList.remove('is-covered'); api.tick(1.6); });
          card.style.transform = '';
          await turned;
          turning = false;
        });
      }
      if (rank !== 1) { if (top) api.music(titleOf(top)); api.pulse(0.5); return; }
      // The year's actor: a dark card first, told after a beat, with their title's theme.
      el.classList.add('is-waiting');
      api.later(reduced() ? 0 : 2600, () => {
        el.classList.remove('is-waiting');
        el.querySelectorAll('.st-veil, .st-hush, .st-tease').forEach((x) => x.classList.add(x.classList.contains('st-tease') ? 'is-told' : 'is-revealed'));
        flash(cardBurst);
        if (top) api.music(titleOf(top));
        api.pulse(1);
      });
    },
  };
}

function discoveriesScene(d, v) {
  const rows = (d.play.new_shows || []).slice(0, 8);
  const count = (d.discovery && d.discovery.new_series) || rows.length;
  const ring = h('div', { class: 'st-orbit' }, rows.map((r, i) => h('div', { class: 'st-orbit-item', style: { '--i': String(i), '--n': String(rows.length) } }, pic(r.image_item_id, 160, 'st-orbit-img is-round', r.name))));
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-art' }, h('div', { class: 'st-orbit-stage st-in' }, ring)),
    h('div', { class: 'st-words' }, eyebrow(T('new_eyebrow')),
      big(V(v, 'new_big', { shows: ac(T('new_shows_n', { count })) })),
      line(P('new_line', { title: b(rows[0].name || ''), day: dayF().format(atDate(rows[0].first_at)) }))));
  return { el, enter(api) { api.music(titleOf(rows[0])); } };
}

function recordsScene(d, v) {
  const tiles = [];
  const r = d.records || {};
  const binge = r.biggest_binge;
  if (binge) tiles.push(h('div', { class: 'st-record st-in' }, pic(binge.image_item_id, 160, 'st-record-img'), h('div', null, h('i', null, T('rec_binge')), b(binge.series_name || ''), h('span', null, T('rec_binge_sub', { episodes: t('terms.episode', { count: binge.episodes || 0 }), day: dayLongF().format(parseDay(binge.date)) })))));
  const long = r.longest_play;
  if (long && long.duration_s) tiles.push(h('div', { class: 'st-record st-in' }, h('span', { class: 'st-record-icon' }, icon('timer', 28)), h('div', null, h('i', null, T('rec_longest')), b(duration(long.duration_s)), h('span', null, long.name || ''))));
  const st = r.longest_streak;
  if (st && st.days > 1) tiles.push(h('div', { class: 'st-record st-in' }, h('span', { class: 'st-record-icon' }, icon('flame', 28)), h('div', null, h('i', null, T('rec_streak')), b(T('days_n', { count: st.days })), h('span', null, T('rec_streak_sub')))));
  const again = r.most_rewatched;
  if (again) tiles.push(h('div', { class: 'st-record st-in' }, h('span', { class: 'st-record-icon' }, icon('repeat', 28)), h('div', null, h('i', null, T('rec_again')), b(again.name || ''), h('span', null, T('rec_again_sub', { count: again.plays || 0 })))));
  const el = h('div', { class: 'st-slide st-split' },
    h('div', { class: 'st-words' }, eyebrow(T('rec_eyebrow')), big(V(v, 'rec_big', { records: ac(T('rec_word')) }))),
    h('div', { class: 'st-art' }, h('div', { class: 'st-records' }, tiles)));
  return { el, enter(api) { if (binge) api.music(titleOf({ image_item_id: binge.image_item_id, name: binge.series_name })); } };
}

function yearsScene(d, v, past) {
  let at = 0, apiRef = null;
  const chips = h('div', { class: 'st-years st-in' }, past.map((p, i) => h('button', { type: 'button', class: 'st-year', 'data-tap': '1', onClick: (e) => { e.stopPropagation(); show(i, true); } }, String(p.year))));
  const body = h('div', { class: 'st-split st-year-body' });
  const THEMES = ['violet', 'coral', 'teal', 'gold', 'green'];
  function show(i, byHand) {
    at = i;
    const p = past[i];
    [...chips.children].forEach((c, j) => c.classList.toggle('is-on', j === i));
    chips.children[i].scrollIntoView({ inline: 'center', block: 'nearest', behavior: reduced() ? 'auto' : 'smooth' });
    const s = p.show, m = p.movie;
    const face = s || m || {};
    body.replaceChildren(
      h('div', { class: 'st-art' }, h('div', { class: 'st-year-photo' }, pic(face.image_item_id, 480, 'st-year-img'))),
      h('div', { class: 'st-words' },
        h('p', { class: 'st-count st-year-num' }, String(p.year)),
        s ? line(P('year_show', { title: b(s.name || ''), time: b(duration(s.watch_s)) })) : null,
        m ? line(P('year_movie', { title: b(m.name || '') })) : null,
        line(T('year_total', { time: duration(p.watch_s) }))));
    if (apiRef) {
      apiRef.theme(THEMES[i % THEMES.length]);
      apiRef.music(titleOf(face));
      if (byHand) apiRef.hold();
      apiRef.pulse(0.7);
    }
  }
  const el = h('div', { class: 'st-slide st-center st-years-slide' }, eyebrow(VT(v, 'years_eyebrow')), body, chips);
  return {
    el,
    enter(api) { apiRef = api; show(0, false); },
    // Going on walks the years first, then leaves the slide.
    next() { if (at + 1 < past.length) { show(at + 1, true); return true; } return false; },
    prev() { if (at > 0) { show(at - 1, true); return true; } return false; },
  };
}

function summaryCard(d, v) {
  const tot = d.totals || {};
  const shows = (d.play.shows || []).slice(0, 5), films = (d.play.movies || []).slice(0, 5);
  const hero = heroOf(d);
  const persona = d.persona && !v.server;
  return h('div', { class: 'st-summary st-in' },
    h('div', { class: 'st-summary-art' }, pic(hero && hero.image_item_id, 480, 'st-summary-img')),
    h('div', { class: 'st-summary-cols' },
      h('div', null, h('i', null, T('sum_shows')), h('ol', null, shows.map((x) => h('li', null, x.name)))),
      h('div', null, h('i', null, T('sum_movies')), h('ol', null, films.map((x) => h('li', null, x.name))))),
    h('div', { class: 'st-summary-cols' },
      h('div', null, h('i', null, T('sum_hours')), h('b', null, hoursNum(tot.watch_s))),
      h('div', null, h('i', null, persona ? T('sum_viewer') : t('pages.recap.plays_label')), h('b', null, persona ? t(`pages.recap.persona.name.${d.persona.key}`) : num(tot.plays)))),
    h('p', { class: 'st-summary-foot' }, h('img', { src: '/assets/mark-dark.svg', alt: '' }), T('sum_foot', { year: periodOf(d) })));
}

function outroScene(d, v, controls) {
  const el = h('div', { class: 'st-slide st-split st-outro' },
    h('div', { class: 'st-words' },
      eyebrow(d.in_progress ? T('outro_eyebrow_so_far', { year: periodOf(d) }) : periodOf(d)),
      big(T(d.in_progress ? 'outro_big_so_far' : 'outro_big')),
      line(VT(v, 'outro_line')),
      h('div', { class: 'st-actions st-in' },
        h('button', { type: 'button', class: 'st-pill is-solid', 'data-tap': '1', onClick: (e) => { e.stopPropagation(); controls.save(); } }, icon('download', 15), T('save')),
        h('button', { type: 'button', class: 'st-pill', 'data-tap': '1', onClick: (e) => { e.stopPropagation(); controls.again(); } }, icon('repeat', 15), T('again')),
        h('button', { type: 'button', class: 'st-pill', 'data-tap': '1', onClick: (e) => { e.stopPropagation(); controls.close(); } }, icon('x', 15), T('close')))),
    h('div', { class: 'st-art' }, summaryCard(d, v)));
  return { el };
}

// ---------------------------------------------------------------- the running order
/** The slides of a year, each `{ key, theme, mode, track, scene }`. A slide with nothing to say is left out. */
export function slidesFor(d, v, hooks) {
  const p = d.play || {};
  const shows = p.shows || [], people = p.people || [], records = d.records || {};
  const out = [];
  const add = (x) => out.push(x);
  add({ key: 'intro', theme: 'green', mode: 'rings', energy: 0.5, track: null, scene: () => introScene(d, v) });
  if (records.first_play && records.first_play.item_id) add({ key: 'first', theme: 'coral', mode: 'waves', track: null, scene: () => firstScene(d, v) });
  add({ key: 'hours', theme: 'green', mode: 'waves', energy: 0.4, track: 'keep', scene: () => hoursScene(d, v) });
  if ((d.months || []).some((m) => m.watch_s > 0)) add({ key: 'month', theme: 'violet', mode: 'blobs', track: 'keep', scene: () => monthScene(d, v) });
  if (p.era && p.era.year) add({ key: 'era', theme: 'gold', mode: 'rings', track: p.era.oldest ? titleOf(p.era.oldest) : 'keep', scene: () => eraScene(d, v) });
  if ((p.genres || []).filter((g) => g.top_title).length >= 3) add({ key: 'genres', theme: 'coral', mode: 'blobs', track: 'keep', scene: () => genresScene(d, v) });
  if (d.persona && d.persona.key && !v.server) add({ key: 'persona', theme: 'violet', mode: 'rings', track: 'keep', scene: () => personaScene(d, v) });
  if (shows.length) {
    const n = (d.totals && d.totals.series_count) || shows.length;
    add({ key: 'shows', theme: 'teal', mode: 'waves', track: null, scene: interludeScene(() => [big(V(v, 'shows_big', { shows: ac(T('shows_n', { count: n })) })), line(T('countdown_cue'))]) });
    const order = shows.slice(0, 3).map((s, i) => [i + 1, s]).reverse();
    for (const [rank, s] of order) add({ key: `show${rank}`, theme: ['green', 'teal', 'coral'][rank - 1], mode: 'waves', energy: rank === 1 ? 0.6 : 0.35, hintAfter: rank === 1 ? 22500 : 11500, track: rank === 1 ? null : 'keep', scene: () => countdownScene(d, v, rank, s) });
    add({ key: 'showlist', theme: 'green', mode: 'blobs', track: titleOf(shows[0]), scene: () => topListScene(d, v, { title: VT(v, 'shows_list'), rows: shows, kind: 'show', value: (r) => duration(r.watch_s), unit: (x) => t('terms.play', { count: x }) }) });
  }
  if ((p.movies || []).length >= 2) add({ key: 'films', theme: 'violet', mode: 'waves', track: 'keep', scene: () => crateScene(d, v) });
  if (people.length) {
    // The pack lends its front card from the first actor slide, built with it; that slide uses it when dealt into.
    const firstRank = Math.min(5, people.length), firstActor = people[firstRank - 1];
    let lent = null;
    add({ key: 'pack', theme: 'violet', mode: 'blobs', hintAfter: 0, track: null, scene: () => { lent = actorCardScene(d, v, firstRank, firstActor); return packScene(d, v, lent); } });
    const cards = people.slice(0, 5).map((a, i) => [i + 1, a]).reverse();
    for (const [rank, a] of cards) add({ key: `actor${rank}`, theme: rank === 1 ? 'gold' : 'violet', mode: rank === 1 ? 'rings' : 'blobs', energy: rank === 1 ? 0.7 : 0.3, track: rank === 1 ? null : 'keep', scene: () => actorCardScene(d, v, rank, a) });
    add({ key: 'actorlist', theme: 'violet', mode: 'blobs', track: titleOf(people[0].top_title) || 'keep', scene: () => topListScene(d, v, { title: VT(v, 'actors_list'), rows: people, kind: 'person', value: (r) => duration(r.watch_s), unit: (x) => (x < 60 ? duration(x * 60) : t('pages.recap.hours', { count: Math.round(x / 60) })), round: true }) });
  }
  if ((p.new_shows || []).length) add({ key: 'new', theme: 'teal', mode: 'rings', track: 'keep', scene: () => discoveriesScene(d, v) });
  if (records.biggest_binge || (records.longest_play && records.longest_play.duration_s) || records.most_rewatched) add({ key: 'records', theme: 'gold', mode: 'waves', track: 'keep', scene: () => recordsScene(d, v) });
  const past = (p.past || []).filter((x) => x.show || x.movie);
  if (past.length) {
    add({ key: 'machine', theme: 'violet', mode: 'warp', energy: 0.8, track: null, scene: interludeScene(() => [big(T('machine_big')), line(VT(v, 'machine_line', { year: String(past[0].year) }))]) });
    add({ key: 'years', theme: 'violet', mode: 'warp', energy: 0.4, track: 'keep', scene: () => yearsScene(d, v, past) });
  }
  add({ key: 'outro', theme: 'green', mode: 'rings', energy: 0.45, track: null, scene: () => outroScene(d, v, hooks) });
  return out;
}

// ---------------------------------------------------------------- the player
/**
 * Play a year full screen. `d` is `GET /api/recap`, `v` the page's voice (with `firstName` for your own). Returns a
 * function that closes it. Call it from a click: the browser lets the sound start only from a person's action.
 */
export function playStory(d, v, { onClose = () => {} } = {}) {
  const prevFocus = document.activeElement;
  const coarse = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches;
  const canvas = h('canvas', { class: 'st-bg', 'aria-hidden': 'true' });
  const chip = h('div', { class: 'st-chip-now', 'aria-live': 'polite' });
  const muteBtn = h('button', { type: 'button', class: 'st-icon-btn', 'aria-label': T('mute') }, icon('volumeUp', 18));
  // The volume beside it, out while a pointer is on it (app.css). FinUI's slider is moved by the person only, so when the
  // mute button or M moves the level, it is drawn again at the new one.
  const volBox = h('span', { class: 'st-vol' }, muteBtn);
  let volShown = null;
  const showVolume = (v) => {
    if (v === volShown) return;
    volShown = v;
    const old = volBox.querySelector('.fui-slider'), focused = old && old.contains(document.activeElement);
    const el = slider({ label: T('volume'), min: 0, max: 100, step: 5, value: v, hideLabel: true, format: (x) => pct(x / 100), onChange: (x) => { volShown = x; sound.setVolume(x / 100); } });
    if (old) old.replaceWith(el); else volBox.append(el);
    if (focused) el.querySelector('[role="slider"]').focus();
  };
  const closeBtn = h('button', { type: 'button', class: 'st-icon-btn', 'aria-label': T('close_story') }, icon('x', 18));
  const slides = h('div', { class: 'st-slides' });
  const prevBtn = h('button', { type: 'button', class: 'st-edge st-edge-prev', 'aria-label': T('prev') }, icon('chevronLeft', 26));
  const nextBtn = h('button', { type: 'button', class: 'st-edge st-edge-next', 'aria-label': T('next') }, icon('chevronRight', 26));
  const hint = h('p', { class: 'st-next-hint', 'aria-hidden': 'true' }, T(coarse ? 'hint_tap' : 'hint_click'), icon('chevronRight', 14));
  const root = h('div', { class: 'st', role: 'dialog', 'aria-modal': 'true', tabindex: '-1', 'aria-label': T('story_aria', { year: periodOf(d) }) },
    canvas,
    h('div', { class: 'st-frame' },
      h('header', { class: 'st-top' }, h('div', { class: 'st-bar' }, closeBtn, chip, h('span', { class: 'st-bar-end' }, volBox))),
      slides),
    prevBtn, nextBtn, hint);
  // The page behind is out of reach while the story is up: Tab stays in the story, and nothing is typed under it.
  const behind = [...document.body.children].filter((el) => !el.inert);
  for (const el of behind) el.inert = true;
  document.body.append(root);
  // No picture in the story is dragged out by the browser: a slide across a poster belongs to the story's own gestures.
  root.addEventListener('dragstart', (e) => e.preventDefault());
  const bodyOverflow = document.body.style.overflow;
  document.body.style.overflow = 'hidden';

  const pace = createPace();
  const backdrop = createBackdrop(canvas, { reducedMotion: reduced(), pace });
  if (!backdrop) root.classList.add('no-gl');

  const setChip = ({ track, playing, muted, volume }) => {
    showVolume(muted ? 0 : Math.round(volume * 100));
    muteBtn.replaceChildren(icon(muted ? 'volumeOff' : 'volumeUp', 18));
    muteBtn.setAttribute('aria-label', T(muted ? 'unmute' : 'mute'));
    chip.replaceChildren(track
      ? h('span', { class: 'st-chip-track' + (playing ? ' is-playing' : '') }, h('span', { class: 'st-eq', 'aria-hidden': 'true' }, h('i'), h('i'), h('i')), h('b', null, track.name || ''), h('span', null, ` · ${T('theme')}`))
      : h('img', { class: 'st-chip-mark', src: '/assets/mark-dark.svg', alt: 'FinStats' }));
  };
  const sound = createSound(setChip);
  sound.unlock();
  setChip({ track: null, playing: false, muted: sound.muted, volume: sound.volume });

  // Nothing moves on by itself: each slide waits for a tap, a swipe, an arrow or a key. Inside a slide, its own scene
  // still plays out (a count, a reveal), on the timers `later` keeps.
  let list = [], at = -1, current = null, timers = [], closed = false, hintTimer = 0;
  const hooks = { next: () => go(at + 1), again: () => go(0), close: () => close(), save: () => saveCard(d, v) };
  list = slidesFor(d, v, hooks);

  const api = {
    pace,
    music: (s) => sound.set(s),
    hold: () => {},
    pulse: (x = 0.8) => backdrop && backdrop.pulse(x),
    tick: (x = 1) => sound.tick(x),
    hint: () => { clearTimeout(hintTimer); if (at < list.length - 1) hint.classList.add('is-shown'); },
    theme: (th) => backdrop && backdrop.set(list[at].mode, th, { ms: 900, energy: list[at].energy ?? 0.3 }),
    later: (ms, fn) => { const id = setTimeout(() => { if (!closed) fn(); }, ms); timers.push(id); },
  };

  /** Build a slide's scene, ready to show. */
  function make(i) {
    const sc = list[i].scene();
    sc.el.querySelectorAll('.st-in').forEach((n, k) => n.style.setProperty('--d', String(k)));
    return sc;
  }

  // `prebuilt`: the scene, already built and laid out (a deal put its card in place); `seamless`: the slide before handed
  // its picture over, so the new one appears at once and the old one goes quietly, without its usual blur.
  function go(i, { prebuilt = null, seamless = false } = {}) {
    if (closed) return;
    if (i < 0) i = 0;
    if (i >= list.length) return;
    if (i === at) return;
    timers.forEach(clearTimeout);
    timers = [];
    if (current) {
      const old = current;
      old.el.classList.remove('is-in');
      old.el.classList.add(seamless ? 'is-out-quiet' : 'is-out');
      // A handed-over picture stays a moment longer under the new one, so nothing blinks between them.
      setTimeout(() => { if (old.leave) old.leave(); old.el.remove(); }, seamless ? 400 : 650);
      if (!seamless && old.leave) { old.leave(); old.leave = null; }
    }
    at = i;
    pace.ease();
    const slide = list[i];
    root.dataset.slide = slide.key;
    current = prebuilt || make(i);
    current.el.classList.remove('is-staged');
    current.el.classList.toggle('is-seamless', seamless);
    if (!prebuilt) slides.append(current.el);
    api.seamless = seamless;
    requestAnimationFrame(() => requestAnimationFrame(() => current && current.el.classList.add('is-in')));
    if (backdrop) backdrop.set(slide.mode, slide.theme, { energy: slide.energy ?? 0.3 });
    sound.set(slide.track);
    if (current.enter) current.enter(api);
    prevBtn.disabled = i === 0;
    nextBtn.disabled = i === list.length - 1;
    // How to go on, said quietly once the slide has had its moment (never on the last one).
    hint.classList.remove('is-shown');
    clearTimeout(hintTimer);
    if (i < list.length - 1 && slide.hintAfter !== 0) hintTimer = setTimeout(() => hint.classList.add('is-shown'), slide.hintAfter ?? 4500);
  }

  // A scene with steps of its own (the years) takes the step first. A scene that deals into the next slide (the pack
  // and its front card) does so, and that slide is shown with the card already in its place.
  let handing = false;
  const forward = () => {
    if (handing) return;
    if (current && current.next && current.next()) return;
    const nextSlide = list[at + 1];
    const dealing = current && current.deal && nextSlide && nextSlide.key.startsWith('actor') ? current.deal(slides) : null;
    if (dealing) {
      handing = true;
      hint.classList.remove('is-shown');
      dealing.then((scene) => { handing = false; go(at + 1, { prebuilt: scene, seamless: true }); });
      return;
    }
    go(at + 1);
  };
  // Not while a card is being dealt: the deal ends on the slide after the one it left.
  const backward = () => { if (!handing && !(current && current.prev && current.prev())) go(at - 1); };

  // Touch and mouse: a tap on the left goes back, elsewhere on; a swipe goes either way.
  let down = null;
  slides.addEventListener('pointerdown', (e) => {
    if (e.target.closest('[data-tap], a, button')) return;
    down = { x: e.clientX, y: e.clientY };
  });
  slides.addEventListener('pointerup', (e) => {
    if (!down) return;
    const dx = e.clientX - down.x, dy = e.clientY - down.y;
    down = null;
    if (Math.abs(dy) > 50 && Math.abs(dy) > Math.abs(dx)) { if (dy < 0) forward(); else backward(); return; }
    if (Math.abs(dx) > 50) { if (dx < 0) forward(); else backward(); return; }
    const r = slides.getBoundingClientRect();
    if (e.clientX - r.left < r.width * 0.3) backward(); else forward();
  });
  slides.addEventListener('pointercancel', () => { down = null; });
  prevBtn.addEventListener('click', backward);
  nextBtn.addEventListener('click', forward);
  closeBtn.addEventListener('click', () => close());
  muteBtn.addEventListener('click', () => sound.toggleMute());
  // After a drag the keyboard is the story's again: the arrows turn slides, not the volume. Tab reaches it for the keys.
  volBox.addEventListener('pointerup', (e) => { if (e.target.closest('.fui-slider')) root.focus({ preventScroll: true }); });
  const onKey = (e) => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return;   // the volume's own arrows, and the browser's keys
    const onControl = e.target.closest && e.target.closest('button, a');
    if (e.key === 'Escape') { const sheet = root.querySelector('.st-sheet.is-open'); if (sheet) sheet.classList.remove('is-open'); else close(); }
    else if (e.key === 'ArrowRight' || e.key === 'PageDown' || (e.key === ' ' && !onControl)) { e.preventDefault(); forward(); }
    else if (e.key === 'ArrowLeft' || e.key === 'PageUp') backward();
    else if (e.key === 'm' || e.key === 'M') sound.toggleMute();
  };
  document.addEventListener('keydown', onKey);
  const onVis = () => { sound.setAway(document.hidden); if (!backdrop) return; if (document.hidden) backdrop.pause(); else { pace.ease(); backdrop.resume(); } };
  document.addEventListener('visibilitychange', onVis);

  // Back closes the story and stays on the page under it, as Esc does.
  const dropLayer = openLayer(() => close());
  function close() {
    if (closed) return;
    closed = true;
    dropLayer();
    timers.forEach(clearTimeout);
    clearTimeout(hintTimer);
    if (current && current.leave) current.leave();
    document.removeEventListener('keydown', onKey);
    document.removeEventListener('visibilitychange', onVis);
    sound.destroy();
    if (backdrop) backdrop.destroy();
    root.classList.add('is-closing');
    setTimeout(() => root.remove(), 300);
    document.body.style.overflow = bodyOverflow;
    for (const el of behind) el.inert = false;
    if (prevFocus && prevFocus.focus) prevFocus.focus();
    onClose();
  }

  go(0);
  // The story itself has the keyboard (space goes on); a focused button would take space as its own click.
  root.focus({ preventScroll: true });
  return close;
}
