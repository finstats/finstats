// Hand-rolled SVG charts. Colors follow the entity (Movie is always series 1), come from app.css' tokens
// (Obsidian's hues in the dark, washi dyes in the light, each held at 3:1 against its theme's card), and
// text never wears a series color. A token is a string 'var(--x)', so it goes on through style, never an
// SVG presentation attribute.

import { h, s, num, bytes, duration, durationExact, dayLabel, dayLabelLong, dayLabelYear, methodLabel, pct, clock, parseDay } from './dom.js';
import { sortable, plainTable, chartTable } from './tables.js';
import { columns } from './columns.js';
import { morph, takeOver, showing, lerp } from './morph.js';
import { play } from '../finmotion/core/motion.js';
import { t, lang } from './i18n.js';

export const TYPES = [
  { key: 'Movie', label: t('charts.types.movies'), color: 'var(--series-1)' },
  { key: 'Episode', label: t('charts.types.episodes'), color: 'var(--series-2)' },
  { key: 'Audio', label: t('charts.types.music'), color: 'var(--series-3)' },
  { key: 'Other', label: t('common.other'), color: 'var(--series-4)' },
];
// Time in company against time alone: its own two colours, never an entity's.
export const TOGETHER = [
  { key: 'together', label: t('charts.together'), color: 'var(--single)' },
  { key: 'alone', label: t('charts.alone'), color: 'var(--alone)' },
];
export const METHODS = [
  { key: 'DirectPlay', color: 'var(--series-1)' },
  { key: 'DirectStream', color: 'var(--series-2)' },
  { key: 'Transcode', color: 'var(--series-3)' },
];
const SINGLE = 'var(--single)';
const REWIND = 'var(--series-3)';   // marks on the retention chart: two colours already validated for the columns
const SUBS = 'var(--series-4)';
const HEAT_EMPTY = 'var(--heat-0)';
const HEAT_RAMP = ['var(--heat-1)', 'var(--heat-2)', 'var(--heat-3)', 'var(--heat-4)', 'var(--heat-5)', 'var(--heat-6)'];
const TIME_STEPS = [60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 172800, 360000, 720000, 1800000, 3600000];
// Monday first, as the heatmap's rows come; 1 January 2024 was a Monday.
const weekdays = (weekday) => Array.from({ length: 7 }, (_, i) => new Intl.DateTimeFormat(lang(), { weekday }).format(new Date(2024, 0, 1 + i)));
const DAYS = weekdays('short');
const DAYS_LONG = weekdays('long');
const upFirst = (str) => str.charAt(0).toLocaleUpperCase(lang()) + str.slice(1);

// ---------------------------------------------------------------- tooltip (FinUI's; re-exported for the map)
import { showTip, hideTip, tipShown, tipRows } from '../finui/components/tooltip/tooltip.js';
export { showTip, hideTip, tipShown };

// ---------------------------------------------------------------- helpers
function responsive(wrap, draw) {
  let last = 0;
  const ro = new ResizeObserver(() => {
    const w = Math.floor(wrap.clientWidth);
    if (w > 0 && Math.abs(w - last) >= 2) { last = w; draw(w); }
  });
  ro.observe(wrap);
}

function niceTicks(max, count = 4) {
  if (max <= 0) return [0, 1];
  const raw = max / count;
  const mag = Math.pow(10, Math.floor(Math.log10(raw)));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((x) => x >= raw) || 10 * mag;
  const ticks = [];
  for (let v = 0; v < max + step * 0.999; v += step) ticks.push(Math.round(v * 1000) / 1000);
  return ticks;
}

export function legend(items) {
  return h('ul', { class: 'legend' }, items.map((it) =>
    h('li', null, h('span', { class: 'legend-swatch', style: { background: it.color } }), it.label,
      it.value != null ? h('span', { class: 'legend-value mono' }, it.value) : null)));
}

const fmtMetric = (metric, v) => (metric === 'plays' ? t('terms.play', { count: v }) : duration(v));

/** A counted phrase ("3 plays") as a tooltip writes it: the number, and the words after it. */
export function counted(key, n) {
  const text = t(key, { count: n }), v = num(n);
  return text.startsWith(v) ? [v, text.slice(v.length).trim()] : [text, ''];
}
const arrowsAria = (label) => t('charts.arrows_aria', { label });

// ---------------------------------------------------------------- stacked columns
/** daily: [{date, plays, watch_s, by_type: {Movie:[plays, watch_s], …}}] */
/** `series`: which keys of `by_type` are stacked, and their colours; the media types unless told otherwise. */
export function columnsChart({ daily, bucket = 'day', metric = 'watch_s', series = TYPES }) {
  const idx = metric === 'plays' ? 0 : 1;
  const rows = daily || [];
  const val = (d, key) => ((d.by_type && d.by_type[key]) || [0, 0])[idx] || 0;
  const total = (d) => (metric === 'plays' ? d.plays : d.watch_s) || 0;
  const max = Math.max(0, ...rows.map(total));
  const used = series.filter((t) => rows.some((d) => val(d, t.key) > 0));

  const wrap = h('div', { class: 'chart', tabindex: rows.length && max > 0 ? 0 : null, role: 'group',
    'aria-label': t(`charts.columns_aria.${metric === 'plays' ? 'plays' : 'watch_s'}.${['week', 'month'].includes(bucket) ? bucket : 'day'}`) });
  if (!rows.length || max <= 0) {
    wrap.append(h('div', { class: 'fui-empty--chart' }, t('plays_table.empty_range')));
    return wrap;
  }

  const plot = h('div', { class: 'chart-plot' });
  wrap.append(plot);
  if (used.length >= 2) wrap.append(legend(used));

  const H = 232, M = { l: 44, r: 8, t: 10, b: 24 };
  // Asked for while the chart this one replaces is still on the page: once it draws, that one is gone.
  const name = 'columns ' + series[0].key;
  let active = -1, geom = null, band = null, drawn = null, before = takeOver(name);

  // y scale: time-aware steps for watch time (30m, 1h, 6h…), integers for plays
  let ticks, tickLabel;
  if (metric === 'plays') {
    ticks = [...new Set(niceTicks(max).map((t) => Math.ceil(t)))];
    tickLabel = (t) => num(t);
  } else {
    const step = TIME_STEPS.find((st) => max / st <= 5) || Math.ceil(max / 5 / 3600000) * 3600000;
    ticks = [];
    for (let v = 0; v < max + step * 0.999; v += step) ticks.push(v);
    tickLabel = (v) => (v === 0 ? '0' : step < 3600 ? duration(v) : t('units.hours', { count: v / 3600 }));
  }
  const top = ticks[ticks.length - 1];

  function draw(w) {
    if (drawn) drawn.stop();
    drawn = columns({ name, before, w, H, M, ticks, top, tickLabel, measure: metric, labelRoom: 72, labelEdge: 24, order: series.map((x) => x.key),
      items: rows.map((d) => ({ key: `${bucket} ${d.date}`, at: parseDay(d.date).getTime(), label: dayLabel(d.date), segs: used.map((x) => ({ id: x.key, color: x.color, v: val(d, x.key) })) })) });
    before = null;   // another width is no other data
    const { svg, under, slot, bw, pw, ph } = drawn;
    geom = { slot, pw };
    band = s('rect', { class: 'col-band', x: 0, y: M.t, width: Math.max(slot, bw + 4), height: ph, rx: 3, visibility: 'hidden' });
    under.append(band);

    const hit = s('rect', { x: M.l, y: M.t, width: pw, height: ph, fill: 'transparent' });
    hit.addEventListener('pointermove', (e) => {
      const r = hit.getBoundingClientRect();
      setActive(Math.max(0, Math.min(rows.length - 1, Math.floor(((e.clientX - r.left) / r.width) * rows.length))));
    });
    hit.addEventListener('pointerleave', () => { if (document.activeElement !== wrap) setActive(-1); });
    svg.append(hit);
    plot.replaceChildren(svg);
    drawn.shownBy(svg);
    if (active >= 0) setActive(active);
  }

  function setActive(i) {
    active = i;
    if (!band || !geom) return;
    if (i < 0) { band.setAttribute('visibility', 'hidden'); hideTip(); return; }
    const bwid = Number(band.getAttribute('width'));
    const bx = M.l + geom.slot * i + geom.slot / 2 - bwid / 2;
    band.setAttribute('x', bx);
    band.setAttribute('visibility', 'visible');
    const d = rows[i];
    const pr = plot.getBoundingClientRect();
    const title = bucket === 'week' ? t('charts.week_of', { date: dayLabelLong(d.date) }) : dayLabelLong(d.date);
    const content = tipRows(title,
      used.filter((t) => val(d, t.key) > 0).map((t) => ({ color: t.color, value: fmtMetric(metric, val(d, t.key)), label: t.label })),
      { value: fmtMetric(metric, total(d)), label: t('charts.total') });
    showTip({ left: pr.left + bx, width: bwid, top: pr.top + M.t, bottom: pr.bottom }, content);
  }

  wrap.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      const n = rows.length;
      setActive(active < 0 ? n - 1 : Math.max(0, Math.min(n - 1, active + (e.key === 'ArrowRight' ? 1 : -1))));
    } else if (e.key === 'Escape') setActive(-1);
  });
  wrap.addEventListener('focus', () => { if (active < 0) setActive(rows.length - 1); });
  wrap.addEventListener('blur', () => setActive(-1));

  responsive(wrap, draw);
  return wrap;
}

export function columnsTable({ daily, bucket = 'day', series = TYPES }) {
  const rows = (daily || []).slice().reverse();
  const cell = (d, key) => ((d.by_type && d.by_type[key]) || [0, 0]);
  return chartTable(
    h('table', { class: 'fui-data-table' },
      h('thead', null, h('tr', null,
        h('th', null, bucket === 'week' ? t('charts.week_of_head') : t('charts.date')), h('th', { class: 'r' }, t('charts.plays')), h('th', { class: 'r' }, t('terms.watch_time')),
        series.map((t) => h('th', { class: 'r' }, t.label)))),
      h('tbody', null, rows.map((d) => h('tr', null,
        h('td', { class: 'mono', dataset: { sort: String(parseDay(d.date).getTime()) } }, dayLabelYear(d.date)),
        h('td', { class: 'mono r' }, num(d.plays)),
        h('td', { class: 'mono r', title: durationExact(d.watch_s) }, duration(d.watch_s)),
        series.map((t) => h('td', { class: 'mono r' }, cell(d, t.key)[1] ? duration(cell(d, t.key)[1]) : '–')))))));
}

// ---------------------------------------------------------------- heatmap
export function heatmap({ data, metric = 'plays' }) {
  const grid = (data && data[metric]) || [];
  const other = (data && data[metric === 'plays' ? 'watch_s' : 'plays']) || [];
  const max = Math.max(0, ...grid.flat());
  const wrap = h('div', { class: 'chart heat', tabindex: max > 0 ? 0 : null, role: 'group',
    'aria-label': t('charts.heat_aria') });
  if (max <= 0) { wrap.append(h('div', { class: 'fui-empty--chart' }, t('plays_table.empty_range'))); return wrap; }

  const plot = h('div', { class: 'chart-plot' });
  wrap.append(plot, h('div', { class: 'heat-scale' }, h('span', null, t('charts.less')),
    [HEAT_EMPTY, ...HEAT_RAMP].map((c) => h('span', { class: 'heat-swatch', style: { background: c } })), h('span', null, t('charts.more'))));

  const L = 34, T = 4, B = 20, G = 2, CH = 20;
  let cells = [], active = null, cw = 0, before = takeOver('heat ' + metric);
  const color = (v) => (v <= 0 ? HEAT_EMPTY : HEAT_RAMP[Math.min(HEAT_RAMP.length - 1, Math.floor((v / max) * HEAT_RAMP.length - 1e-9))]);
  const hour = (x) => String(x).padStart(2, '0') + ':00';

  function draw(w) {
    cw = (w - L - G * 23) / 24;
    const Hh = T + 7 * CH + 6 * G + B;
    const svg = s('svg', { width: w, height: Hh, viewBox: `0 0 ${w} ${Hh}`, 'aria-hidden': 'true' });
    cells = [];
    const colors = [];
    for (let d = 0; d < 7; d++) {
      const y = T + d * (CH + G);
      svg.append(s('text', { x: 0, y: y + CH / 2 + 3.5, class: 'tick' }, DAYS[d]));
      cells[d] = [];
      for (let hr = 0; hr < 24; hr++) {
        const v = (grid[d] && grid[d][hr]) || 0;
        const rect = s('rect', { x: L + hr * (cw + G), y, width: Math.max(1, cw), height: CH, rx: 3, style: { fill: color(v) }, class: 'heat-cell' });
        rect.addEventListener('pointerenter', () => setActive(d, hr));
        cells[d][hr] = rect;
        colors.push(color(v));
        svg.append(rect);
      }
    }
    for (let hr = 0; hr < 24; hr += 3) {
      svg.append(s('text', { x: L + hr * (cw + G) + cw / 2, y: Hh - 5, class: 'tick', 'text-anchor': 'middle' }, String(hr).padStart(2, '0')));
    }
    svg.addEventListener('pointerleave', () => { if (document.activeElement !== wrap) setActive(null); });
    plot.replaceChildren(svg);
    // Each hour goes from the colour it had: the same hours stand in the same places whatever the range.
    if (before) cells.flat().forEach((rect, i) => { if (before[i] !== colors[i]) play(rect, [{ fill: before[i] }, { fill: colors[i] }], 'glide', { fill: 'none' }); });
    before = null;
    showing('heat ' + metric, svg, () => colors);
  }

  function setActive(d, hr) {
    if (active) cells[active[0]]?.[active[1]]?.classList.remove('is-active');
    if (d == null) { active = null; hideTip(); return; }
    active = [d, hr];
    const rect = cells[d][hr];
    rect.classList.add('is-active');
    const v = (grid[d] && grid[d][hr]) || 0, o = (other[d] && other[d][hr]) || 0;
    const plays = metric === 'plays' ? v : o, watch = metric === 'plays' ? o : v;
    const [playsValue, playsLabel] = counted('terms.play', plays);
    showTip(rect.getBoundingClientRect(), h('div', null,
      h('div', { class: 'fui-tooltip__title' }, `${upFirst(DAYS_LONG[d])} ${hour(hr)}–${hour((hr + 1) % 24)}`),
      h('div', { class: 'fui-tooltip__row' }, h('strong', null, playsValue), h('span', null, playsLabel)),
      h('div', { class: 'fui-tooltip__row' }, h('strong', null, duration(watch)), h('span', null, t('charts.watched')))));
  }

  wrap.addEventListener('keydown', (e) => {
    const mv = { ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [-1, 0], ArrowDown: [1, 0] }[e.key];
    if (mv) {
      e.preventDefault();
      const [d, hr] = active || [0, 0];
      setActive(Math.max(0, Math.min(6, d + mv[0])), Math.max(0, Math.min(23, hr + mv[1])));
    } else if (e.key === 'Escape') setActive(null);
  });
  wrap.addEventListener('focus', () => { if (!active) setActive(0, 0); });
  wrap.addEventListener('blur', () => setActive(null));

  responsive(wrap, draw);
  return wrap;
}

export function heatmapTable({ data }) {
  const plays = (data && data.plays) || [];
  return chartTable(
    h('table', { class: 'fui-data-table fui-data-table--dense' },
      h('thead', null, h('tr', null, h('th', null, t('charts.plays')), Array.from({ length: 24 }, (_, i) => h('th', { class: 'r' }, String(i).padStart(2, '0'))))),
      h('tbody', null, DAYS.map((d, i) => h('tr', null, h('th', { scope: 'row', dataset: { sort: String(i) } }, d),
        Array.from({ length: 24 }, (_, hr) => h('td', { class: 'mono r' }, num((plays[i] && plays[i][hr]) || 0))))))));
}

// ---------------------------------------------------------------- stacked bar (part-to-whole, ≤ 6 parts)
/** items: [{label, value, color, display}] */
export function stackedBar(items, { ariaLabel = '' } = {}) {
  const total = items.reduce((a, b) => a + (b.value || 0), 0);
  if (total <= 0) return h('div', { class: 'fui-empty--chart' }, t('plays_table.empty_range'));
  // Drawn again, each part goes from the share it had, a new one from nothing.
  const before = takeOver('parts ' + ariaLabel), shares = Object.fromEntries(items.map((it) => [it.label, (it.value || 0) / total]));
  const bar = h('div', { class: 'sbar', role: 'group', 'aria-label': ariaLabel },
    items.filter((it) => it.value > 0).map((it) => {
      const seg = h('div', { class: 'sbar-seg', tabindex: 0, style: { flexGrow: String(it.value / total), background: it.color },
        'aria-label': `${it.label}: ${it.display}, ${pct(it.value / total, 1)}` });
      const show = () => showTip(seg.getBoundingClientRect(), tipRows(it.label, [{ color: it.color, value: it.display, label: pct(it.value / total, 1) }]));
      seg.addEventListener('pointerenter', show);
      seg.addEventListener('focus', show);
      seg.addEventListener('pointerleave', hideTip);
      seg.addEventListener('blur', hideTip);
      if (before) play(seg, [{ flexGrow: before[it.label] || 0 }, { flexGrow: it.value / total }], 'glide', { fill: 'none' });
      return seg;
    }));
  showing('parts ' + ariaLabel, bar, () => shares);
  return h('div', { class: 'sbar-wrap' }, bar,
    h('ul', { class: 'legend legend-values' }, items.map((it) => h('li', null,
      h('span', { class: 'legend-swatch', style: { background: it.color } }),
      h('span', { class: 'legend-name' }, it.label),
      h('span', { class: 'legend-value mono' }, it.display),
      h('span', { class: 'legend-pct mono' }, pct(it.value / total, 1))))));
}

export function methodsBar(methods, metric = 'plays') {
  const byName = Object.fromEntries((methods || []).map((m) => [m.name, m]));
  const known = METHODS.map((m) => ({ ...m, row: byName[m.key] })).filter((m) => m.row);
  const items = known.map((m) => ({ label: methodLabel(m.key), color: m.color, value: m.row[metric] || 0, display: fmtMetric(metric, m.row[metric] || 0) }));
  const rest = (methods || []).filter((m) => !METHODS.some((k) => k.key === m.name));
  if (rest.length) {
    const v = rest.reduce((a, b) => a + (b[metric] || 0), 0);
    if (v > 0) items.push({ label: t('common.other'), color: 'var(--series-4)', value: v, display: fmtMetric(metric, v) });
  }
  return stackedBar(items, { ariaLabel: t('charts.methods_aria') });
}

// ---------------------------------------------------------------- ranked bucket list (it is its own table)
/** buckets: [{name, plays, watch_s}]: one color for every bar, as the categories are nominal. */
export function bucketList(buckets, { labelFn = (x) => x, empty = t('charts.nothing_recorded'), watch = true } = {}) {
  const rows = buckets || [];
  if (!rows.length || !rows.some((b) => (b.plays || 0) > 0 || (b.watch_s || 0) > 0)) return h('div', { class: 'fui-empty--chart fui-empty--chart-sm' }, empty);
  const max = Math.max(1, ...rows.map((b) => b.plays || 0));
  return sortable(h('table', { class: 'buckets' },
    h('thead', null, h('tr', null, h('th', null, t('charts.name')), h('th', { 'data-nosort': '' }, h('span', { class: 'sr-only' }, t('charts.share'))), h('th', { class: 'r' }, t('charts.plays')), watch ? h('th', { class: 'r' }, t('terms.watch_time')) : null)),
    h('tbody', null, rows.map((b) => h('tr', null,
      h('th', { scope: 'row', class: 'bucket-name', title: labelFn(b.name) }, labelFn(b.name)),
      h('td', { class: 'bucket-bar' }, h('span', { class: 'bucket-track' },
        (b.plays || 0) > 0 ? h('span', { class: 'bucket-fill', style: { width: Math.max(1.5, ((b.plays || 0) / max) * 100) + '%', background: SINGLE } }) : null)),
      h('td', { class: 'mono r bucket-plays' }, num(b.plays)),
      watch ? h('td', { class: 'mono r bucket-watch', title: durationExact(b.watch_s) }, duration(b.watch_s)) : null)))));
}

/** Library make-up: [{name, count, size_bytes}]: bar by count, value = count, faint = size on disk. */
export function libBucketList(buckets, { labelFn = (x) => x, empty = t('charts.nothing_yet'), unit = t('charts.files') } = {}) {
  const rows = (buckets || []).filter((b) => b && b.name != null);
  if (!rows.length) return h('div', { class: 'fui-empty--chart fui-empty--chart-sm' }, empty);
  const max = Math.max(1, ...rows.map((b) => b.count || 0));
  const anySize = rows.some((b) => (b.size_bytes || 0) > 0);
  return sortable(h('table', { class: 'buckets' },
    h('thead', null, h('tr', null, h('th', null, t('charts.name')), h('th', { 'data-nosort': '' }, h('span', { class: 'sr-only' }, t('charts.share'))), h('th', { class: 'r' }, unit), anySize ? h('th', { class: 'r' }, t('charts.size')) : null)),
    h('tbody', null, rows.map((b) => h('tr', null,
      h('th', { scope: 'row', class: 'bucket-name', title: labelFn(b.name) }, labelFn(b.name)),
      h('td', { class: 'bucket-bar' }, h('span', { class: 'bucket-track' },
        (b.count || 0) > 0 ? h('span', { class: 'bucket-fill', style: { width: Math.max(1.5, ((b.count || 0) / max) * 100) + '%', background: SINGLE } }) : null)),
      h('td', { class: 'mono r bucket-plays' }, num(b.count)),
      anySize ? h('td', { class: 'mono r bucket-watch' }, b.size_bytes ? bytes(b.size_bytes) : '–') : null)))));
}

// ---------------------------------------------------------------- single-series columns
/**
 * rows: [{label, title, value}] in display order. One series → one colour, no legend
 * (the card title says what is plotted). `unit` writes a value with its words: (n) => t('terms.title', { count: n }).
 */
export function simpleColumns({ rows, unit = (n) => t('charts.items', { count: n }), ariaLabel = t('charts.column_chart'), empty = t('charts.nothing_yet') }) {
  const data = rows || [];
  const max = Math.max(0, ...data.map((d) => Number(d.value) || 0));
  const wrap = h('div', { class: 'chart', tabindex: data.length && max > 0 ? 0 : null, role: 'group', 'aria-label': arrowsAria(ariaLabel) });
  if (!data.length || max <= 0) { wrap.append(h('div', { class: 'fui-empty--chart' }, empty)); return wrap; }
  const plot = h('div', { class: 'chart-plot' });
  wrap.append(plot);

  const H = 200, M = { l: 40, r: 8, t: 10, b: 24 };
  const ticks = [...new Set(niceTicks(max).map((t) => Math.ceil(t)))];
  const top = ticks[ticks.length - 1] || 1;
  let active = -1, geom = null, band = null, drawn = null, before = takeOver(ariaLabel);
  const fmt = unit; // the number with its word, in the form its language gives that number

  function draw(w) {
    if (drawn) drawn.stop();
    drawn = columns({ name: ariaLabel, before, w, H, M, ticks, top, tickLabel: num, measure: '', labelRoom: 64, labelEdge: 20, order: ['one'],
      items: data.map((d) => ({ key: d.title || d.label, label: d.label, segs: [{ id: 'one', color: SINGLE, v: Number(d.value) || 0 }] })) });
    before = null;   // another width is no other data
    const { svg, under, slot, bw, pw, ph } = drawn;
    geom = { slot };
    band = s('rect', { class: 'col-band', x: 0, y: M.t, width: Math.max(slot, bw + 4), height: ph, rx: 3, visibility: 'hidden' });
    under.append(band);
    const hit = s('rect', { x: M.l, y: M.t, width: pw, height: ph, fill: 'transparent' });
    hit.addEventListener('pointermove', (e) => {
      const r = hit.getBoundingClientRect();
      setActive(Math.max(0, Math.min(data.length - 1, Math.floor(((e.clientX - r.left) / r.width) * data.length))));
    });
    hit.addEventListener('pointerleave', () => { if (document.activeElement !== wrap) setActive(-1); });
    svg.append(hit);
    plot.replaceChildren(svg);
    drawn.shownBy(svg);
    if (active >= 0) setActive(active);
  }
  function setActive(i) {
    active = i;
    if (!band || !geom) return;
    if (i < 0) { band.setAttribute('visibility', 'hidden'); hideTip(); return; }
    const bwid = Number(band.getAttribute('width'));
    const bx = M.l + geom.slot * i + geom.slot / 2 - bwid / 2;
    band.setAttribute('x', bx);
    band.setAttribute('visibility', 'visible');
    const d = data[i], pr = plot.getBoundingClientRect();
    showTip({ left: pr.left + bx, width: bwid, top: pr.top + M.t, bottom: pr.bottom },
      tipRows(d.title || d.label, [{ color: SINGLE, value: fmt(Number(d.value) || 0), label: '' }]));
  }
  wrap.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      setActive(active < 0 ? data.length - 1 : Math.max(0, Math.min(data.length - 1, active + (e.key === 'ArrowRight' ? 1 : -1))));
    } else if (e.key === 'Escape') setActive(-1);
  });
  wrap.addEventListener('focus', () => { if (active < 0) setActive(data.length - 1); });
  wrap.addEventListener('blur', () => setActive(-1));
  responsive(wrap, draw);
  return wrap;
}

/** simpleColumns' table. `write` says a value: whole numbers, unless the chart's have a decimal. */
export function simpleColumnsTable({ rows, head = [t('charts.period'), t('charts.count')], write = num }) {
  return chartTable(h('table', { class: 'fui-data-table' },
    h('thead', null, h('tr', null, h('th', null, head[0]), h('th', { class: 'r' }, head[1]))),
    h('tbody', null, (rows || []).map((d, i) => [d, i]).reverse().map(([d, i]) => h('tr', null,
      h('td', { class: 'mono', dataset: { sort: String(i) } }, d.title || d.label), h('td', { class: 'mono r' }, write(d.value)))))));
}

// ---------------------------------------------------------------- retention: a title on a position axis
/** Where a title loses its viewers: the share still watching at every bucket edge, and under it, per
 *  bucket, how many rewound to there and how many switched subtitles on there. `curve` has one point
 *  per edge (n + 1), `rewinds` and `subtitles` one count per bucket (n). */
export function retentionChart({ runtime_s, bucket_s, curve, rewinds = [], subtitles = [], ariaLabel = t('charts.where_people_stop'), empty = t('charts.not_enough_plays') }) {
  const pts = curve || [];
  const n = Math.max(0, pts.length - 1);
  const wrap = h('div', { class: 'chart chart-retention', tabindex: n ? 0 : null, role: 'group', 'aria-label': arrowsAria(ariaLabel) });
  if (!n || !(runtime_s > 0) || !(bucket_s > 0)) { wrap.append(h('div', { class: 'fui-empty--chart' }, empty)); return wrap; }
  const plot = h('div', { class: 'chart-plot' });
  wrap.append(plot);
  const sum = (a) => (a || []).reduce((x, y) => x + (Number(y) || 0), 0);
  const totals = { rewinds: sum(rewinds), subtitles: sum(subtitles) };
  const markMax = Math.max(1, ...(rewinds || []).map(Number), ...(subtitles || []).map(Number));
  const H = 240, RUG = 22, M = { l: 40, r: 8, t: 10, b: 18 + RUG + 4 };
  const edge = (k) => Math.min(k * bucket_s, runtime_s);
  let active = -1, geom = null, band = null;

  function draw(w) {
    const pw = w - M.l - M.r, ph = H - M.t - M.b;
    const x = (sec) => M.l + (sec / runtime_s) * pw;
    const y = (v) => M.t + ph - v * ph;
    geom = { x };
    const svg = s('svg', { width: w, height: H, viewBox: `0 0 ${w} ${H}`, 'aria-hidden': 'true' });
    for (const t of [0, 0.25, 0.5, 0.75, 1]) {
      const ty = Math.round(y(t)) + 0.5;
      svg.append(s('line', { x1: M.l, x2: w - M.r, y1: ty, y2: ty, class: t === 0 ? 'axis-line' : 'grid-line' }));
      svg.append(s('text', { x: M.l - 8, y: ty + 3.5, class: 'tick', 'text-anchor': 'end' }, pct(t)));
    }
    const step = TIME_STEPS.find((st) => runtime_s / st <= 6) || runtime_s;
    for (let t = 0; t <= runtime_s; t += step) {
      if (x(t) + 24 > w && t > 0) break;
      svg.append(s('text', { x: x(t), y: M.t + ph + 14, class: 'tick', 'text-anchor': t === 0 ? 'start' : 'middle' }, clock(t)));
    }
    // The curve holds each value from its edge to the next: a step, and the area under it.
    let d = `M${x(0)},${y(pts[0])}`;
    for (let k = 1; k <= n; k++) d += ` H${x(edge(k))} V${y(pts[k])}`;
    svg.append(s('path', { class: 'ret-area', style: { fill: SINGLE }, d: `${d} V${y(0)} H${x(0)} Z` }));
    svg.append(s('path', { class: 'ret-line', style: { stroke: SINGLE }, d }));
    // The rug: rewinds on the left half of each bucket, subtitle switch-ons on the right.
    const rugTop = M.t + ph + 22, rugBase = H - 4;
    svg.append(s('line', { x1: M.l, x2: w - M.r, y1: rugBase + 0.5, y2: rugBase + 0.5, class: 'grid-line' }));
    for (let i = 0; i < n; i++) {
      const bx = x(edge(i)), bw = Math.max(1, x(edge(i + 1)) - bx), half = Math.max(1, bw / 2 - 0.5);
      const rw = Number(rewinds[i]) || 0, sb = Number(subtitles[i]) || 0;
      if (rw) svg.append(s('rect', { class: 'ret-mark', style: { fill: REWIND }, x: bx, y: rugBase - (rw / markMax) * (rugBase - rugTop), width: half, height: (rw / markMax) * (rugBase - rugTop) }));
      if (sb) svg.append(s('rect', { class: 'ret-mark', style: { fill: SUBS }, x: bx + half + 1, y: rugBase - (sb / markMax) * (rugBase - rugTop), width: half, height: (sb / markMax) * (rugBase - rugTop) }));
    }
    band = s('rect', { class: 'col-band', x: 0, y: M.t, width: 1, height: H - M.t - 4, rx: 3, visibility: 'hidden' });
    svg.append(band);
    const hit = s('rect', { x: M.l, y: M.t, width: pw, height: H - M.t - 4, fill: 'transparent' });
    hit.addEventListener('pointermove', (e) => {
      const r = hit.getBoundingClientRect();
      const sec = ((e.clientX - r.left) / r.width) * runtime_s;
      setActive(Math.max(0, Math.min(n - 1, Math.floor(sec / bucket_s))));
    });
    hit.addEventListener('pointerleave', () => { if (document.activeElement !== wrap) setActive(-1); });
    svg.append(hit);
    plot.replaceChildren(svg);
    if (active >= 0) setActive(active);
  }
  function setActive(i) {
    active = i;
    if (!band || !geom) return;
    if (i < 0) { band.setAttribute('visibility', 'hidden'); hideTip(); return; }
    const bx = geom.x(edge(i)), bw = Math.max(2, geom.x(edge(i + 1)) - bx);
    band.setAttribute('x', bx); band.setAttribute('width', bw);
    band.setAttribute('visibility', 'visible');
    const pr = plot.getBoundingClientRect();
    const rows = [{ color: SINGLE, value: pct(pts[i]), label: t('charts.still_watching_tip') }];
    const rw = Number(rewinds[i]) || 0, sb = Number(subtitles[i]) || 0;
    const tipRow = (color, [value, label]) => ({ color, value, label });
    if (rw) rows.push(tipRow(REWIND, counted('charts.rewinds_here', rw)));
    if (sb) rows.push(tipRow(SUBS, counted('charts.subtitles_here', sb)));
    showTip({ left: pr.left + bx, width: bw, top: pr.top + M.t, bottom: pr.bottom }, tipRows(`${clock(edge(i))} – ${clock(edge(i + 1))}`, rows));
  }
  wrap.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      setActive(active < 0 ? 0 : Math.max(0, Math.min(n - 1, active + (e.key === 'ArrowRight' ? 1 : -1))));
    } else if (e.key === 'Escape') setActive(-1);
  });
  wrap.addEventListener('focus', () => { if (active < 0) setActive(0); });
  wrap.addEventListener('blur', () => setActive(-1));
  responsive(wrap, draw);
  wrap.append(legend([{ color: SINGLE, label: t('charts.still_watching') },
    totals.rewinds ? { color: REWIND, label: t('charts.rewinds'), value: num(totals.rewinds) } : null,
    totals.subtitles ? { color: SUBS, label: t('charts.subtitles_switched_on'), value: num(totals.subtitles) } : null].filter(Boolean)));
  return wrap;
}

export function retentionTable({ runtime_s, bucket_s, curve, rewinds = [], subtitles = [] }) {
  const pts = curve || [];
  const n = Math.max(0, pts.length - 1);
  const edge = (k) => Math.min(k * bucket_s, runtime_s);
  return chartTable(h('table', { class: 'fui-data-table' },
    h('thead', null, h('tr', null, h('th', null, t('charts.from')), h('th', { class: 'r' }, t('charts.still_watching')), h('th', { class: 'r' }, t('charts.rewinds')), h('th', { class: 'r' }, t('charts.subtitles_on')))),
    h('tbody', null, Array.from({ length: n }, (_, i) => h('tr', null,
      h('td', { class: 'mono', dataset: { sort: String(edge(i)) } }, clock(edge(i))), h('td', { class: 'mono r' }, pct(pts[i])),
      h('td', { class: 'mono r' }, num(rewinds[i] || 0)), h('td', { class: 'mono r' }, num(subtitles[i] || 0)))))));
}

// ---------------------------------------------------------------- client × play method
/** rows: [{client, direct_play, direct_stream, transcode, watch_s}]: a small three-part bar per client. */
export function clientMethods(rows) {
  const data = (rows || []).filter((r) => r && ((r.direct_play || 0) + (r.direct_stream || 0) + (r.transcode || 0)) > 0);
  if (!data.length) return h('div', { class: 'fui-empty--chart fui-empty--chart-sm' }, t('plays_table.empty_range'));
  const keys = ['direct_play', 'direct_stream', 'transcode'];
  return plainTable(h('table', { class: 'fui-data-table fui-data-table--dense cm-table' },
    h('thead', null, h('tr', null, h('th', null, t('plays_table.client')), h('th', { class: 'cm-barcol', 'data-nosort': '' }, h('span', { class: 'sr-only' }, t('charts.split'))),
      METHODS.map((m) => h('th', { class: 'r' }, methodLabel(m.key))))),
    h('tbody', null, data.map((r) => {
      const total = keys.reduce((a, k) => a + (r[k] || 0), 0);
      return h('tr', null,
        h('th', { scope: 'row', class: 'cm-client', title: r.client || '' }, r.client || t('charts.unknown_client')),
        h('td', { class: 'cm-barcol' }, h('span', { class: 'sbar sbar-sm', role: 'img',
          'aria-label': METHODS.map((m, i) => `${methodLabel(m.key)} ${pct((r[keys[i]] || 0) / total)}`).join(', ') },
          METHODS.map((m, i) => (r[keys[i]] || 0) > 0 ? h('span', { class: 'sbar-seg', style: { flexGrow: String(r[keys[i]]), background: m.color } }) : null))),
        keys.map((k) => h('td', { class: 'mono r' }, r[k] ? num(r[k]) : h('span', { class: 'muted' }, '0'))));
    }))));
}
export const methodLegend = () => legend(METHODS.map((m) => ({ color: m.color, label: methodLabel(m.key) })));

// ---------------------------------------------------------------- sparkline
export function sparkline(values, { w = 104, hgt = 30 } = {}) {
  const v = (values || []).map((x) => Number(x) || 0);
  if (v.length < 2 || Math.max(...v) <= 0) return null;
  // The last point is a dot of radius 3.5 with a 2 px ring: 5 px of room keeps all of it inside the drawing.
  const max = Math.max(...v), pad = 5;
  const x = (i) => pad + (i / (v.length - 1)) * (w - pad * 2);
  const y = (val) => hgt - pad - (val / max) * (hgt - pad * 2);
  const pts = v.map((val, i) => `${x(i).toFixed(1)},${y(val).toFixed(1)}`).join(' ');
  return s('svg', { class: 'spark', width: w, height: hgt, viewBox: `0 0 ${w} ${hgt}`, 'aria-hidden': 'true' },
    s('polyline', { points: pts, fill: 'none', style: { stroke: 'var(--spark)' }, 'stroke-width': 1.5, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' }),
    s('circle', { cx: x(v.length - 1), cy: y(v[v.length - 1]), r: 3.5, style: { fill: 'var(--peak)', stroke: 'var(--bg-2)' }, 'stroke-width': 2 }));
}

// ---------------------------------------------------------------- radar
/**
 * A radar of up to twelve buckets, one spoke each, clockwise from the top in the order given.
 * It shows the *shape* of someone's taste at a glance; the list view stays one click away for
 * reading the actual values, and every point also answers to hover and the arrow keys.
 */
export function radarChart(buckets, { metric = 'watch_s', ariaLabel = t('charts.radar_chart'), empty = t('charts.nothing_recorded') } = {}) {
  const data = (buckets || []).filter((b) => b && b.name !== 'Other' && Number(b[metric]) > 0).slice(0, 12);
  if (data.length < 3) return h('div', { class: 'fui-empty--chart fui-empty--chart-sm' }, data.length ? t('charts.radar_too_few') : empty);
  const n = data.length;
  const W = 520, H = 360, cx = W / 2, cy = H / 2 + 4, R = 118;
  const max = Math.max(...data.map((d) => Number(d[metric])));
  const at = (i, r) => { const a = -Math.PI / 2 + (i * 2 * Math.PI) / n; return [cx + Math.cos(a) * r, cy + Math.sin(a) * r]; };
  const ring = (k) => data.map((_, i) => at(i, R * k).map((v) => v.toFixed(1)).join(',')).join(' ');
  // Square-root scale: with a linear one a single dominant genre flattens everything else into the centre.
  const rOf = (d) => R * Math.max(0.06, Math.sqrt(Number(d[metric]) / max));
  const pts = data.map((d, i) => at(i, rOf(d)));
  const fmt = (d) => (metric === 'watch_s' ? duration(d.watch_s) : t('terms.play', { count: d.plays }));

  const before = takeOver('radar ' + ariaLabel), area = s('polygon', { class: 'radar-area' });
  const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, class: 'radar-svg', role: 'img', 'aria-hidden': 'true' },
    [0.25, 0.5, 0.75, 1].map((k) => s('polygon', { points: ring(k), class: 'radar-ring' })),
    data.map((_, i) => { const [x, y] = at(i, R); return s('line', { x1: cx, y1: cy, x2: x.toFixed(1), y2: y.toFixed(1), class: 'radar-spoke' }); }),
    area,
    data.map((d, i) => {
      const [lx, ly] = at(i, R + 16);
      const anchor = Math.abs(lx - cx) < 8 ? 'middle' : lx > cx ? 'start' : 'end';
      const t = s('text', { x: lx.toFixed(1), y: (ly + (ly < cy - R * 0.6 ? -2 : ly > cy + R * 0.6 ? 10 : 4)).toFixed(1), 'text-anchor': anchor, class: 'radar-label' });
      t.textContent = d.name.length > 18 ? d.name.slice(0, 17) + '…' : d.name;
      return t;
    }));
  const dots = pts.map(([x, y], i) => { const c = s('circle', { cx: x.toFixed(1), cy: y.toFixed(1), r: 4.5, class: 'radar-dot' }); svg.append(c); return c; });
  // generous invisible targets: a 9 px dot is a pinpoint
  const hits = pts.map(([x, y], i) => { const c = s('circle', { cx: x.toFixed(1), cy: y.toFixed(1), r: 14, class: 'radar-hit' }); svg.append(c); return c; });

  // Drawn again, the shape goes from the one before it: each corner from as far out as that shape reached that way.
  const reach = data.map(rOf), start = reach.map((v, i) => (before ? before(i / n) : v));
  let now = reach;
  morph((p) => {
    now = reach.map((v, i) => lerp(start[i], v, p));
    const corners = now.map((v, i) => at(i, v).map((c) => c.toFixed(1)));
    area.setAttribute('points', corners.map((c) => c.join(',')).join(' '));
    corners.forEach(([x, y], i) => { dots[i].setAttribute('cx', x); dots[i].setAttribute('cy', y); });
  });
  // How far out the shape reaches at a part of the way round: on a corner its own, between two on the straight line.
  const reachAt = (turn) => {
    const i = Math.floor(turn * n + 1e-9) % n, part = Math.max(0, turn * n - i), a = now[i], b = now[(i + 1) % n], step = (2 * Math.PI) / n;
    return part < 1e-6 ? a : (a * b * Math.sin(step)) / (a * Math.sin(part * step) + b * Math.sin((1 - part) * step));
  };
  const wrap = h('div', { class: 'chart radar', tabindex: 0, role: 'group', 'aria-label': arrowsAria(ariaLabel) }, svg);
  let active = -1;
  function setActive(i) {
    if (active >= 0) dots[active].classList.remove('is-active');
    active = i;
    if (i < 0) { hideTip(); return; }
    dots[i].classList.add('is-active');
    const total = data.reduce((a, d) => a + Number(d[metric]), 0) || 1;
    showTip(dots[i].getBoundingClientRect(), tipRows(data[i].name, [{ color: SINGLE, value: fmt(data[i]), label: t('charts.of_these', { share: pct(Number(data[i][metric]) / total) }) }]));

  }
  hits.forEach((hEl, i) => { hEl.addEventListener('pointerenter', () => setActive(i)); hEl.addEventListener('pointerleave', () => setActive(-1)); });
  wrap.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') { e.preventDefault(); setActive((active + 1) % n); }
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') { e.preventDefault(); setActive((active - 1 + n) % n); }
    else if (e.key === 'Escape') setActive(-1);
  });
  wrap.addEventListener('blur', () => setActive(-1));
  showing('radar ' + ariaLabel, wrap, () => reachAt);
  return wrap;
}
